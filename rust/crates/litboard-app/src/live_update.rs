//! 真实 GitHub Releases 非阻塞更新检查服务：请求 `releases/latest` 并执行语义版本比较。

#[path = "guarded_http.rs"]
pub(crate) mod guarded_http;
#[path = "update_download.rs"]
mod update_download;
#[path = "update_fallback.rs"]
mod update_fallback;
#[path = "update_identity.rs"]
mod identity;
#[path = "update_cache.rs"]
mod cache;
#[path = "update_lifecycle.rs"]
mod lifecycle;
#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;
pub(crate) use cache::fetch as fetch_update;
pub(crate) use identity::is_portable;
const CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
pub use update_download::{Receipt, ReleaseAsset, download_verified_update};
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

type ReleaseCheck = (UpdateStatus, Option<ReleaseAsset>, String);

/// 真实非阻塞 GitHub Releases 更新检查协调器（支持测试注入 Mock HTTP 客户端）。
pub struct LiveUpdateService {
    client: Option<Arc<dyn EnrichHttpClient>>,
    tx: mpsc::Sender<(ReleaseCheck, Option<Receipt>)>,
    rx: mpsc::Receiver<(ReleaseCheck, Option<Receipt>)>,
    pub(crate) next_check: Option<std::time::Instant>,
    pub(crate) config: Option<std::path::PathBuf>,
    pub(crate) portable: bool,
    pub(crate) verified: Option<Receipt>,
    pub(crate) pending: Option<ReleaseAsset>,
    pub(crate) latest_notes: String,
    pub(crate) silent_check: bool,
    waker: SharedWaker,
}

impl LiveUpdateService {
    /// 创建受限的线上更新服务。
    pub fn new(waker: SharedWaker) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            client: None, tx, rx, waker, verified: None, pending: None,
            latest_notes: String::new(), silent_check: false, next_check: None,
            config: None, portable: is_portable(),
        }
    }

    /// 注入测试用元数据客户端。
    pub fn with_client(client: Arc<dyn EnrichHttpClient>, waker: SharedWaker) -> Self {
        Self { client: Some(client), ..Self::new(waker) }
    }

    /// 替换底层 HTTP 客户端（供测试动态注入）。
    pub fn set_client(&mut self, client: Arc<dyn EnrichHttpClient>) {
        self.client = Some(client);
    }

    /// 异步检查版本并保留同次响应的校验信息与更新日志。
    pub fn start_check(&self, current_version: impl Into<String>) {
        self.spawn_check(current_version.into(), 0);
    }

    /// 延迟若干秒后静默检查更新，不阻断启动首帧。
    pub fn start_delayed_check(&self, current_version: impl Into<String>, delay_secs: u64) {
        self.spawn_check(current_version.into(), delay_secs);
    }

    /// 判断是否使用测试替身，避免外部请求。
    pub(crate) fn mocked(&self) -> bool { self.client.is_some() }

    /// 启动后台线程执行版本请求并在完成后唤醒界面。
    fn spawn_check(&self, current: String, delay_secs: u64) {
        let client = self.client.clone();
        let tx = self.tx.clone();
        let waker = Arc::clone(&self.waker);
        let portable = self.portable;
        let config = self.config.clone();
        thread::spawn(move || {
            if delay_secs > 0 {
                thread::sleep(std::time::Duration::from_secs(delay_secs));
            }
            let cached = config.and_then(|path| cache::restore(&path, portable));
            let status = release_check(client.as_deref(), &current, portable);
            let _ = tx.send((status, cached));
            crate::agent_commands::wake_cpui(&Some(waker));
        });
    }

    /// 非阻塞拉取后台更新检查结果。
    pub fn drain_statuses(&mut self) -> Vec<UpdateStatus> {
        let mut out = Vec::new();
        while let Ok(((st, pending, notes), cached)) = self.rx.try_recv() {
            self.next_check = Some(std::time::Instant::now() + CHECK_INTERVAL);
            self.merge_cache(&st, pending.as_ref(), cached);
            self.pending = pending;
            self.latest_notes = notes;
            out.push(st);
        }
        out
    }

    /// 仅当官方摘要匹配时恢复可执行权限。
    fn merge_cache(&mut self, status: &UpdateStatus, asset: Option<&ReleaseAsset>, cached: Option<Receipt>) {
        let Some(mut receipt) = cached else { self.verified = None; return };
        if let Some(asset) = asset && receipt.matches(asset) {
            receipt.trusted = asset.digest.as_ref().is_some_and(|hash| {
                hash.eq_ignore_ascii_case(&format!("sha256:{}", receipt.expected))
                    && hash.starts_with("sha256:")
            });
            self.verified = Some(receipt);
        } else if matches!(status, UpdateStatus::Error(_)) {
            receipt.trusted = self.verified.as_ref().is_some_and(|old| {
                old.trusted && old.path == receipt.path && old.expected == receipt.expected
            });
            self.verified = Some(receipt);
        } else {
            self.verified = None;
        }
    }
}

/// 同步查询并比较 GitHub 发行版本。
pub fn check_github_release_sync(
    client: &dyn EnrichHttpClient,
    current_version: &str,
) -> UpdateStatus {
    release_check(Some(client), current_version, is_portable()).0
}

/// 生产元数据请求仅访问固定 API，不允许跳转。
fn fetch_release(client: Option<&dyn EnrichHttpClient>) -> Result<(u16, String), String> {
    let accept = "application/vnd.github+json";
    if let Some(mock) = client { return mock.get_text(GITHUB_LATEST_RELEASE_URL, &[("Accept", accept)]); }
    let resp = update_fallback::call_builtin(GITHUB_LATEST_RELEASE_URL, Some(accept), 12)?;
    let status = resp.status();
    let mut text = String::new();
    resp.into_reader().take(4_194_305).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if text.len() > 4_194_304 { return Err("发行元数据过大".into()); }
    Ok((status, text))
}

/// 从同一发布响应提取版本、可验证安装包与更新日志；生产环境 API 受限时自动回退到网页发布页。
fn release_check(client: Option<&dyn EnrichHttpClient>, current: &str, portable: bool) -> ReleaseCheck {
    let api_err = match fetch_release(client) {
        Ok((200, body)) => match serde_json::from_str::<Value>(&body) {
            Ok(val) => {
                let status = parse_release_response(&val, current);
                let avail = matches!(status, UpdateStatus::Available { .. });
                let asset = if avail { update_download::select_for(&val, Some(portable)) } else { None };
                let notes = if avail { extract_release_notes(&val) } else { String::new() };
                return (status, asset, notes);
            }
            Err(e) => format!("解析版本 JSON 失败：{e}"),
        },
        Ok((status, _)) => format!("GitHub API 返回 HTTP {status}"),
        Err(err) => err,
    };
    if client.is_none() {
        return match update_fallback::fetch_via_web_fallback(current, portable) {
            Ok(ok) => ok,
            Err(web_err) => (UpdateStatus::Error(merge_check_errors(&api_err, &web_err)), None, String::new()),
        };
    }
    (UpdateStatus::Error(api_err), None, String::new())
}

/// 合并主接口与备用发布页错误，避免相同原因重复拼接。
fn merge_check_errors(api_err: &str, web_err: &str) -> String {
    if api_err == web_err {
        format!("{api_err}（主接口与备用发布页均不可达）")
    } else {
        format!("{api_err}；备用发布页也失败：{web_err}")
    }
}

/// 提取并截断 GitHub Release 更新说明 Markdown。
fn extract_release_notes(val: &Value) -> String {
    let raw = val.get("body").and_then(Value::as_str).unwrap_or("").trim();
    if raw.is_empty() { return String::new(); }
    let mut out: String = raw.chars().take(6000).collect();
    if raw.chars().count() > 6000 { out.push_str("\n\n…"); }
    out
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
