//! 取消令牌、超时守卫与可注入时钟，支撑无睡眠确定性测试与跨层中止。

use crate::error::NetError;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 可跨线程共享的轻量取消令牌。
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    /// 创建一个未取消的令牌。
    pub fn new() -> Self {
        Self { cancelled: Arc::new(AtomicBool::new(false)) }
    }

    /// 触发取消标记，所有共享副本即时可见。
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// 判断令牌是否已取消。
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// 若已取消则返回 `NetError::Cancelled`。
    pub fn check(&self) -> Result<(), NetError> {
        if self.is_cancelled() { Err(NetError::Cancelled) } else { Ok(()) }
    }
}

/// 可注入时钟抽象，便于测试节流、退避和超时逻辑。
pub trait Clock: Send + Sync {
    /// 返回当前单调毫秒时间戳。
    fn now_ms(&self) -> u64;

    /// 推进或等待指定毫秒数，并在等待前检查取消状态。
    fn sleep_ms(&self, ms: u64, cancel: &CancelToken) -> Result<(), NetError>;
}

/// 使用系统时钟与真实线程休眠的默认时钟实现。
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    fn sleep_ms(&self, ms: u64, cancel: &CancelToken) -> Result<(), NetError> {
        cancel.check()?;
        let mut remaining = ms;
        while remaining > 0 {
            let slice = remaining.min(25);
            std::thread::sleep(Duration::from_millis(slice));
            cancel.check()?;
            remaining -= slice;
        }
        Ok(())
    }
}

/// 用于测试的确定性虚拟时钟，推进时间而不真实睡眠。
#[derive(Debug)]
pub struct MockClock {
    now: AtomicU64,
    slept_total: AtomicU64,
}

impl MockClock {
    /// 以指定起始毫秒创建虚拟时钟。
    pub fn new(start_ms: u64) -> Self {
        Self { now: AtomicU64::new(start_ms), slept_total: AtomicU64::new(0) }
    }

    /// 手动推进虚拟时间。
    pub fn advance(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    /// 返回累计通过 `sleep_ms` 推进的总毫秒数。
    pub fn slept_ms(&self) -> u64 {
        self.slept_total.load(Ordering::SeqCst)
    }
}

impl Clock for MockClock {
    fn now_ms(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }

    fn sleep_ms(&self, ms: u64, cancel: &CancelToken) -> Result<(), NetError> {
        cancel.check()?;
        self.now.fetch_add(ms, Ordering::SeqCst);
        self.slept_total.fetch_add(ms, Ordering::SeqCst);
        cancel.check()
    }
}

/// 基于可注入时钟的超时守卫。
#[derive(Debug, Clone, Copy)]
pub struct TimeoutGuard {
    started_ms: u64,
    timeout_ms: u64,
}

impl TimeoutGuard {
    /// 记录起始时刻与允许的最大超时毫秒数。
    pub fn start(clock: &dyn Clock, timeout_ms: u64) -> Self {
        Self { started_ms: clock.now_ms(), timeout_ms }
    }

    /// 检查是否已超过截止时间。
    pub fn check(&self, clock: &dyn Clock) -> Result<(), NetError> {
        let elapsed = clock.now_ms().saturating_sub(self.started_ms);
        if self.timeout_ms > 0 && elapsed > self.timeout_ms {
            return Err(NetError::Timeout(self.timeout_ms));
        }
        Ok(())
    }
}
