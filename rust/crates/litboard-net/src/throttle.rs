//! 按主机速率节流、并发槽位与 Retry-After / 配额冷却控制。

use crate::cancel::{CancelToken, Clock};
use crate::error::NetError;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// 超过该秒数的 429 视为长周期配额耗尽，直接进入主机冷却。
pub const QUOTA_RETRY_SECS_THRESHOLD: u64 = 120;
/// 主机配额冷却封顶时间（30 分钟）。
pub const QUOTA_BLOCK_MAX_MS: u64 = 30 * 60 * 1000;

/// 单主机节流策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostThrottlePolicy {
    /// 允许的最大并发请求数（至少为 1）。
    pub concurrency: usize,
    /// 相邻两次派发的最小毫秒间隔。
    pub min_interval_ms: u64,
}

impl Default for HostThrottlePolicy {
    fn default() -> Self {
        Self { concurrency: 2, min_interval_ms: 400 }
    }
}

#[derive(Debug)]
struct HostState {
    policy: HostThrottlePolicy,
    in_flight: usize,
    last_dispatch_ms: Option<u64>,
    blocked_until_ms: u64,
    quota_secs: u64,
}

impl HostState {
    /// 使用指定策略初始化主机状态。
    fn new(policy: HostThrottlePolicy) -> Self {
        Self {
            policy,
            in_flight: 0,
            last_dispatch_ms: None,
            blocked_until_ms: 0,
            quota_secs: 0,
        }
    }
}

/// 主机节流器：按主机维护最小间隔、并发槽位与配额冷却。
#[derive(Debug, Clone)]
pub struct HostThrottle {
    default_policy: HostThrottlePolicy,
    hosts: Arc<Mutex<HashMap<String, HostState>>>,
}

impl HostThrottle {
    /// 以给定默认策略创建节流器。
    pub fn new(default_policy: HostThrottlePolicy) -> Self {
        Self { default_policy, hosts: Arc::new(Mutex::new(HashMap::new())) }
    }

    /// 为特定主机配置独立并发与最小间隔。
    pub fn set_policy(&self, host: &str, policy: HostThrottlePolicy) {
        let mut map = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        let normalized = HostThrottlePolicy {
            concurrency: policy.concurrency.max(1),
            min_interval_ms: policy.min_interval_ms,
        };
        let entry = map
            .entry(host.to_ascii_lowercase())
            .or_insert_with(|| HostState::new(normalized));
        entry.policy = normalized;
    }

    /// 获取目标主机的发送许可，按需等待最小间隔并在配额冷却期快速失败。
    pub fn acquire(
        &self,
        host: &str,
        clock: &dyn Clock,
        cancel: &CancelToken,
    ) -> Result<ThrottlePermit, NetError> {
        let key = host.to_ascii_lowercase();
        loop {
            cancel.check()?;
            let wait_ms = self.try_claim_slot(&key, clock.now_ms())?;
            if wait_ms == 0 {
                return Ok(ThrottlePermit { host: key, hosts: Arc::clone(&self.hosts) });
            }
            clock.sleep_ms(wait_ms, cancel)?;
        }
    }

    /// 尝试占用并发槽位，返回还需等待的毫秒数（0 表示已占用成功）。
    fn try_claim_slot(&self, key: &str, now_ms: u64) -> Result<u64, NetError> {
        let mut map = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        let state = map.entry(key.to_string()).or_insert_with(|| HostState::new(self.default_policy));
        if now_ms < state.blocked_until_ms {
            return Err(NetError::QuotaBlocked {
                host: key.to_string(),
                retry_after_secs: state.quota_secs,
            });
        }
        if state.in_flight >= state.policy.concurrency {
            return Ok(state.policy.min_interval_ms.max(10));
        }
        if let Some(last) = state.last_dispatch_ms {
            let next_ok = last.saturating_add(state.policy.min_interval_ms);
            if now_ms < next_ok {
                return Ok(next_ok - now_ms);
            }
        }
        state.in_flight += 1;
        state.last_dispatch_ms = Some(now_ms);
        Ok(0)
    }

    /// 根据上游 429 与 Retry-After 记录短退避或长周期配额冷却。
    pub fn record_rate_limit(
        &self,
        host: &str,
        retry_after_secs: Option<u64>,
        now_ms: u64,
    ) -> Option<NetError> {
        let secs = retry_after_secs.unwrap_or(0);
        if secs <= QUOTA_RETRY_SECS_THRESHOLD {
            return None;
        }
        let key = host.to_ascii_lowercase();
        let mut map = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        let state = map.entry(key.clone()).or_insert_with(|| HostState::new(self.default_policy));
        let block_ms = secs.saturating_mul(1000).min(QUOTA_BLOCK_MAX_MS);
        state.quota_secs = secs;
        state.blocked_until_ms = now_ms.saturating_add(block_ms);
        Some(NetError::QuotaBlocked { host: key, retry_after_secs: secs })
    }
}

/// 并发槽位 RAII 许可，离开作用域自动归还。
#[derive(Debug)]
pub struct ThrottlePermit {
    host: String,
    hosts: Arc<Mutex<HashMap<String, HostState>>>,
}

impl Drop for ThrottlePermit {
    fn drop(&mut self) {
        let mut map = self.hosts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = map.get_mut(&self.host) {
            state.in_flight = state.in_flight.saturating_sub(1);
        }
    }
}

/// 解析 `Retry-After` 响应头（支持非负整数秒数）。
pub fn parse_retry_after_secs(headers: &HashMap<String, String>) -> Option<u64> {
    let raw = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
        .map(|(_, v)| v.trim())?;
    raw.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v.ceil() as u64)
}
