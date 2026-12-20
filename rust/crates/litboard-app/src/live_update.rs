//! 真实 GitHub Releases 非阻塞更新检查服务：请求 `releases/latest` 并执行语义版本比较。

use crate::live_enrich_http::{EnrichHttpClient, UreqHttpClient};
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
pub const APP_CURRENT_VERSION: &str = "0.2.0";

/// 真实非阻塞 GitHub Releases 更新检查协调器（支持测试注入 Mock HTTP 客户端）。
pub struct LiveUpdateService {
    client: Arc<dyn EnrichHttpClient>,
    tx: mpsc::Sender<UpdateStatus>,
    rx: mpsc::Receiver<UpdateStatus>,
    waker: SharedWaker,
}

impl LiveUpdateService {
    /// 使用默认 `ureq` + `rustls` 客户端创建在线更新服务。
    pub fn new(waker: SharedWaker) -> Self {
        Self::with_client(Arc::new(UreqHttpClient::default()), waker)
    }

    /// 使用自定义 HTTP 客户端创建更新服务（供单测与集成测试注入模拟响应）。
    pub fn with_client(client: Arc<dyn EnrichHttpClient>, waker: SharedWaker) -> Self {
        let (tx, rx) = mpsc::channel();
        Self { client, tx, rx, waker }
    }

    /// 替换底层 HTTP 客户端（供测试动态注入）。
    pub fn set_client(&mut self, client: Arc<dyn EnrichHttpClient>) {
        self.client = client;
    }

    /// 异步启动后台 GitHub Releases 版本检查并通过 `SharedWaker` 唤醒 UI。
    pub fn start_check(&self, current_version: impl Into<String>) {
        let current = current_version.into();
        let client = Arc::clone(&self.client);
        let tx = self.tx.clone();
        let waker = Arc::clone(&self.waker);
        thread::spawn(move || {
            let status = check_github_release_sync(client.as_ref(), &current);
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
        while let Ok(st) = self.rx.try_recv() {
            out.push(st);
        }
        out
    }
}

/// 同步查询 GitHub Releases 最新版本并完成语义版本比较。
pub fn check_github_release_sync(
    client: &dyn EnrichHttpClient,
    current_version: &str,
) -> UpdateStatus {
    let headers = [("Accept", "application/vnd.github+json")];
    let (status, body) = match client.get_text(GITHUB_LATEST_RELEASE_URL, &headers) {
        Ok(res) => res,
        Err(err) => return UpdateStatus::Error(err),
    };
    if status != 200 {
        return UpdateStatus::Error(format!("GitHub Releases 返回 HTTP {status}"));
    }
    parse_release_response(&body, current_version)
}

/// 解析 GitHub Releases JSON 载荷并判定是否存在更新版本。
fn parse_release_response(body: &str, current_version: &str) -> UpdateStatus {
    let val: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(e) => return UpdateStatus::Error(format!("解析版本 JSON 失败：{e}")),
    };
    let tag = val.get("tag_name").and_then(Value::as_str).unwrap_or("").trim();
    if tag.is_empty() {
        return UpdateStatus::Error("Release 响应缺少 tag_name".into());
    }
    let raw_url = val
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or("https://github.com/L1nze/LitBoard/releases/latest");
    let release_url = safe_external_url(raw_url)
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
