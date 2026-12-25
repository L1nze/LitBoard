//! WebDAV 节流器：free/pro 请求间隔、30 分钟滚动预算、尾部保留配额与 Retry-After 台账。

use serde::{Deserialize, Serialize};

/// 滚动预算窗口长度：30 分钟（毫秒）。
pub const WINDOW_MS: u64 = 30 * 60 * 1000;
/// 尾部保留请求数：供库终写、校验、配置同步与云端备份使用。
pub const TAIL_RESERVE: usize = 24;

/// 坚果云 / 通用 WebDAV 节流档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PacingProfile {
    /// 免费档：30 分钟 600 次，最小间隔 3100ms。
    #[default]
    Free,
    /// 专业档：30 分钟 1500 次，最小间隔 1250ms。
    Pro,
    /// 通用 WebDAV 无节流档。
    Unlimited,
}

impl PacingProfile {
    /// 返回该档位 30 分钟窗口最大请求数（`None` 表示不限）。
    pub const fn max_per_window(self) -> Option<usize> {
        match self {
            Self::Free => Some(600),
            Self::Pro => Some(1500),
            Self::Unlimited => None,
        }
    }

    /// 返回该档位请求最小间隔（毫秒）。
    pub const fn min_interval_ms(self) -> u64 {
        match self {
            Self::Free => 3100,
            Self::Pro => 1250,
            Self::Unlimited => 0,
        }
    }
}

/// 可落盘至 `sync-asset-ledger.json` 的限流持久化状态。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PacerState {
    /// 30 分钟窗口内已发请求的时间戳列表（毫秒）。
    #[serde(default)]
    pub requests: Vec<u64>,
    /// 限流暂停恢复时间戳（毫秒，0 表示未暂停）。
    #[serde(default)]
    pub resume_at: u64,
}

/// 节流器统计信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacerStats {
    /// 当前窗口内已计数请求量。
    pub requests: usize,
    /// 限流暂停恢复时刻（毫秒，0 表示无暂停）。
    pub resume_at: u64,
}

/// 限流主动暂停错误载荷（对应 `SYNC_RATE_PAUSED`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitPause {
    /// 暂停原因说明。
    pub reason: String,
    /// 建议自动续传恢复时间戳（毫秒）。
    pub resume_at: u64,
}

/// 可注入时钟的 WebDAV 请求节流器。
#[derive(Debug, Clone)]
pub struct WebDavPacer {
    profile: PacingProfile,
    max_per_window: Option<usize>,
    min_interval_ms: u64,
    state: PacerState,
    unpaced_requests: usize,
}

impl WebDavPacer {
    /// 按档位与持久化台账状态构造节流器。
    pub fn new(profile: PacingProfile, state: PacerState) -> Self {
        Self {
            profile,
            max_per_window: profile.max_per_window(),
            min_interval_ms: profile.min_interval_ms(),
            state,
            unpaced_requests: 0,
        }
    }

    /// 允许测试覆盖自定义窗口上限与间隔。
    pub fn with_limits(mut self, max_per_window: Option<usize>, min_interval_ms: u64) -> Self {
        self.max_per_window = max_per_window;
        self.min_interval_ms = min_interval_ms;
        self
    }

    /// 返回当前档位。
    pub const fn profile(&self) -> PacingProfile {
        self.profile
    }

    /// 返回当前可持久化的限流状态快照。
    pub fn state(&self) -> PacerState {
        self.state.clone()
    }

    /// 返回当前窗口统计。
    pub fn stats(&self) -> PacerStats {
        PacerStats {
            requests: if self.unpaced_requests > 0 {
                self.unpaced_requests
            } else {
                self.state.requests.len()
            },
            resume_at: self.state.resume_at,
        }
    }

    /// 清理滑出 30 分钟窗口的历史记录并重置过期暂停时刻。
    fn prune(&mut self, now_ms: u64) {
        let cutoff = now_ms.saturating_sub(WINDOW_MS);
        self.state.requests.retain(|&ts| ts > cutoff);
        if self.state.resume_at > 0 && self.state.resume_at <= now_ms {
            self.state.resume_at = 0;
        }
    }

    /// 申请一次请求槽位：返回调用方应等待的毫秒数，若额度不足或处于暂停期则返回 `Err(RateLimitPause)`。
    pub fn acquire(&mut self, now_ms: u64) -> Result<u64, RateLimitPause> {
        self.prune(now_ms);
        if self.state.resume_at > now_ms {
            return Err(RateLimitPause {
                reason: "窗口恢复中".into(),
                resume_at: self.state.resume_at,
            });
        }
        let Some(limit) = self.max_per_window else {
            if self.min_interval_ms == 0 {
                self.unpaced_requests += 1;
                return Ok(0);
            }
            return Ok(self.record_slot(now_ms));
        };
        if self.state.requests.len() >= limit.saturating_sub(TAIL_RESERVE) {
            let oldest = self.state.requests.first().copied().unwrap_or(now_ms);
            let resume_at = oldest.saturating_add(WINDOW_MS).saturating_add(5_000);
            self.state.resume_at = resume_at;
            return Err(RateLimitPause { reason: "30 分钟请求预算将尽".into(), resume_at });
        }
        Ok(self.record_slot(now_ms))
    }

    /// 计算间隔等待时间并记录实际执行时刻。
    fn record_slot(&mut self, now_ms: u64) -> u64 {
        let last = self.state.requests.last().copied().unwrap_or(0);
        let wait_ms = last.saturating_add(self.min_interval_ms).saturating_sub(now_ms);
        self.state.requests.push(now_ms.saturating_add(wait_ms));
        wait_ms
    }

    /// 记录服务端 429 / 503 限流响应及 `Retry-After` 秒数，更新恢复时刻。
    pub fn note_rate_limited(
        &mut self,
        now_ms: u64,
        retry_after_secs: Option<u64>,
        reason: &str,
    ) -> RateLimitPause {
        let hint_ms = retry_after_secs.unwrap_or(0).saturating_mul(1000);
        let fallback = self
            .state
            .requests
            .first()
            .map_or(now_ms.saturating_add(WINDOW_MS), |&ts| {
                ts.saturating_add(WINDOW_MS).saturating_add(5_000)
            });
        let resume_at = if hint_ms > 0 {
            now_ms.saturating_add(hint_ms).saturating_add(2_000)
        } else {
            fallback
        };
        self.state.resume_at = self.state.resume_at.max(resume_at);
        if self.state.resume_at > now_ms.saturating_add(WINDOW_MS) {
            self.state.requests.clear();
        }
        RateLimitPause { reason: reason.to_owned(), resume_at: self.state.resume_at }
    }
}

/// 返回当前 Unix 毫秒时间戳。
pub fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// 判断目标 URL 是否指向本机回环地址。
pub fn is_localhost_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or(url);
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(h) = authority.strip_prefix('[') {
        h.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

/// 判断 503 响应是否为坚果云限流形态（正文含限流标记或带 `Retry-After`）。
pub fn is_jianguoyun_rate_limit_503(resp: &crate::webdav_types::WebDavResponse) -> bool {
    if resp.header("retry-after").is_some_and(|v| !v.trim().is_empty()) {
        return true;
    }
    let body = String::from_utf8_lossy(&resp.body).to_ascii_lowercase();
    let collapsed: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let compact: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    collapsed.contains("too many requests")
        || collapsed.contains("blocked temporarily")
        || compact.contains("toomanyrequests")
        || compact.contains("blockedtemporarily")
}

/// 带节流器与 429/503 识别的 WebDAV 传输包装器。
pub struct PacedTransport<T> {
    inner: T,
    pacer: WebDavPacer,
    shared_state: std::sync::Arc<std::sync::Mutex<PacerState>>,
    enforce_localhost_sleep: bool,
    sleep_enabled: bool,
}

impl<T> PacedTransport<T> {
    /// 使用指定节流器包装底层 WebDAV 传输。
    pub fn new(inner: T, pacer: WebDavPacer) -> Self {
        let shared_state = std::sync::Arc::new(std::sync::Mutex::new(pacer.state()));
        Self { inner, pacer, shared_state, enforce_localhost_sleep: false, sleep_enabled: true }
    }

    /// 返回随请求实时更新的共享限流状态句柄（供增量落盘台账同步）。
    pub fn shared_pacer_state(&self) -> std::sync::Arc<std::sync::Mutex<PacerState>> {
        std::sync::Arc::clone(&self.shared_state)
    }

    /// 测试开关：是否对本机回环 URL 也执行真实间隔休眠。
    pub fn with_localhost_sleep(mut self, enabled: bool) -> Self {
        self.enforce_localhost_sleep = enabled;
        self
    }

    /// 控制是否执行真实线程休眠（内存桩测试可关闭休眠仍保留预算计数与限流判定）。
    pub fn with_sleep_enabled(mut self, enabled: bool) -> Self {
        self.sleep_enabled = enabled;
        self
    }

    /// 返回当前可持久化的限流状态快照。
    pub fn pacer_state(&self) -> PacerState {
        self.pacer.state()
    }

    /// 返回当前节流器统计信息。
    pub fn pacer_stats(&self) -> PacerStats {
        self.pacer.stats()
    }

    /// 拆箱取回底层传输实例。
    pub fn into_inner(self) -> T {
        self.inner
    }
}

impl<T: crate::webdav_types::WebDavTransport> crate::webdav_types::WebDavTransport for PacedTransport<T> {
    /// 执行带节流与限流状态同步的单次 WebDAV 请求。
    fn execute(
        &mut self,
        request: crate::webdav_types::WebDavRequest,
    ) -> Result<crate::webdav_types::WebDavResponse, crate::SyncError> {
        let now_ms = unix_now_ms();
        let local = is_localhost_url(&request.url);
        let wait_ms = self.pacer.acquire(now_ms).map_err(crate::SyncError::RateLimited)?;
        if let Ok(mut s) = self.shared_state.lock() { *s = self.pacer.state(); }
        if self.sleep_enabled && wait_ms > 0 && (!local || self.enforce_localhost_sleep) {
            std::thread::sleep(std::time::Duration::from_millis(wait_ms));
        }
        let resp = self.inner.execute(request)?;
        let checked = crate::webdav::check_rate_limit(&resp, Some(&mut self.pacer), unix_now_ms());
        if let Ok(mut s) = self.shared_state.lock() { *s = self.pacer.state(); }
        checked?;
        Ok(resp)
    }
}
