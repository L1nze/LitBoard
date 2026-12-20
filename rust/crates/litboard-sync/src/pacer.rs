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
