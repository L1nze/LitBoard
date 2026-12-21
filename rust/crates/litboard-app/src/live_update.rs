//! 真实 GitHub Releases 非阻塞更新检查服务：请求 `releases/latest` 并执行语义版本比较。

#[path = "guarded_http.rs"]
pub(crate) mod guarded_http;
#[path = "update_download.rs"]
mod update_download;
pub use update_download::{ReleaseAsset, download_verified_update};
use crate::live_enrich_http::EnrichHttpClient;
use std::io::Read;
use crate::runner::SharedWaker;
use litboard_platform::{UpdateStatus, safe_external_url};
use serde_json::Value;
use std::cmp::Ordering;
use std::sync::{Arc, mpsc};
use std::thread;

/// LitBoard 官方 GitHub Releases 最新版本接口地址。
pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/L1nze/LitBoard/releases/latest";

/// 当前 Rust 原生客户端语义版本号。
pub const APP_CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 生成独立暂存文件名。
fn next_stage_id() -> String {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{}-{}", std::process::id(), stamp.as_nanos())
}

type ReleaseCheck = (UpdateStatus, Option<ReleaseAsset>);

/// 真实非阻塞 GitHub Releases 更新检查协调器（支持测试注入 Mock HTTP 客户端）。
pub struct LiveUpdateService {
    client: Option<Arc<dyn EnrichHttpClient>>,
    tx: mpsc::Sender<ReleaseCheck>,
    rx: mpsc::Receiver<ReleaseCheck>,
    pub(crate) pending: Option<ReleaseAsset>,
    waker: SharedWaker,
}

impl LiveUpdateService {
    /// 创建受限的线上更新服务。
    pub fn new(waker: SharedWaker) -> Self {
        let (tx, rx) = mpsc::channel();
        Self { client: None, tx, rx, waker, pending: None }
    }

    /// 注入测试用元数据客户端。
    pub fn with_client(client: Arc<dyn EnrichHttpClient>, waker: SharedWaker) -> Self {
        Self { client: Some(client), ..Self::new(waker) }
    }

    /// 替换底层 HTTP 客户端（供测试动态注入）。
    pub fn set_client(&mut self, client: Arc<dyn EnrichHttpClient>) {
        self.client = Some(client);
    }

    /// 异步检查版本并保留同次响应的校验信息。
    pub fn start_check(&self, current_version: impl Into<String>) {
        let current = current_version.into();
        let client = self.client.clone();
        let tx = self.tx.clone();
        let waker = Arc::clone(&self.waker);
        thread::spawn(move || {
            let status = release_check(client.as_deref(), &current);
            let _ = tx.send(status);
            if let Ok(guard) = waker.lock()
                && let Some(w) = guard.as_ref()
            {
                w.wake();
            }
        });
    }

    /// 非阻塞拉取后台更新检查结果。
    pub fn drain_statuses(&mut self) -> Vec<UpdateStatus> {
        let mut out = Vec::new();
        while let Ok((st, pending)) = self.rx.try_recv() {
            self.pending = pending;
            out.push(st);
        }
        out
    }
}

/// 同步查询并比较 GitHub 发行版本。
pub fn check_github_release_sync(
    client: &dyn EnrichHttpClient,
    current_version: &str,
) -> UpdateStatus {
    release_check(Some(client), current_version).0
}

/// 生产元数据请求仅访问固定 API，不允许跳转。
fn fetch_release(client: Option<&dyn EnrichHttpClient>) -> Result<(u16, String), String> {
    let accept = "application/vnd.github+json";
    if let Some(mock) = client { return mock.get_text(GITHUB_LATEST_RELEASE_URL, &[("Accept", accept)]); }
    let resp = guarded_http::client(false, 20).get(GITHUB_LATEST_RELEASE_URL).set("Accept", accept)
        .call().map_err(|e| e.to_string())?;
    let status = resp.status();
    let mut text = String::new();
    resp.into_reader().take(4_194_305).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if text.len() > 4_194_304 { return Err("发行元数据过大".into()); }
    Ok((status, text))
}

/// 从同一发布响应提取版本和可验证安装包。
fn release_check(client: Option<&dyn EnrichHttpClient>, current: &str) -> ReleaseCheck {
    let body = match fetch_release(client) {
        Ok((200, body)) => body,
        Ok((status, _)) => return (UpdateStatus::Error(format!("GitHub Releases 返回 HTTP {status}")), None),
        Err(err) => return (UpdateStatus::Error(err), None),
    };
    let val: Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => return (UpdateStatus::Error(format!("解析版本 JSON 失败：{e}")), None),
    };
    let status = parse_release_response(&val, current);
    let asset = if matches!(status, UpdateStatus::Available { .. }) { update_download::select_asset(&val) } else { None };
    (status, asset)
}

/// 比较发行版本并限制手动下载页来源。
fn parse_release_response(val: &Value, current_version: &str) -> UpdateStatus {
    let tag = val.get("tag_name").and_then(Value::as_str).unwrap_or("").trim();
    if tag.is_empty() {
        return UpdateStatus::Error("Release 响应缺少 tag_name".into());
    }
    let raw_url = val
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or("https://github.com/L1nze/LitBoard/releases/latest");
    let release_url = safe_external_url(raw_url)
        .filter(|s| s.starts_with("https://github.com/L1nze/LitBoard/releases/"))
        .unwrap_or_else(|| "https://github.com/L1nze/LitBoard/releases/latest".into());
    if compare_semver(tag, current_version) == Ordering::Greater {
        UpdateStatus::Available { version: normalize_tag(tag), release_url }
    } else {
        UpdateStatus::UpToDate { current_version: normalize_tag(current_version) }
    }
}

/// 执行语义化版本比较（支持 `v` 前缀、三段数字与预发布后缀比较）。
pub fn compare_semver(a: &str, b: &str) -> Ordering {
    let (pa, pre_a) = split_semver(a);
    let (pb, pre_b) = split_semver(b);
    for (x, y) in pa.iter().zip(pb.iter()) {
        match x.cmp(y) {
            Ordering::Equal => continue,
            non_eq => return non_eq,
        }
    }
    match (pre_a.is_empty(), pre_b.is_empty()) {
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ => pre_a.cmp(pre_b),
    }
}

/// 拆解版本字符串为主次修订三元组与可选预发布标识。
fn split_semver(raw: &str) -> ([u64; 3], &str) {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, pre) = trimmed.split_once('-').unwrap_or((trimmed, ""));
    let mut nums = [0u64; 3];
    for (slot, part) in nums.iter_mut().zip(core.split('.')) {
        *slot = part.parse::<u64>().unwrap_or(0);
    }
    (nums, pre)
}

/// 标准化带 `v` 前缀的版本展示标签。
fn normalize_tag(raw: &str) -> String {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    format!("v{clean}")
}
