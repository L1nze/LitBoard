//! 共享检索截止时间，避免多个来源的失败等待累加。

use super::LiveDiscoveryClient;
use litboard_net::{HttpClient, HttpRequest, HttpResponse, SseStream, CancelToken, NetError};
use std::sync::Arc;
use std::time::{Instant, Duration};

struct TimedClient {
    inner: Arc<dyn HttpClient>,
    end: Instant,
}

impl LiveDiscoveryClient {
    /// 单次证据检索工作使用独立限时客户端。
    pub fn with_deadline(&self, end: Instant) -> Self {
        let mut next = self.clone();
        next.http = Arc::new(TimedClient { inner: self.http.clone(), end });
        if let Some(client) = &self.rank_client {
            next.rank_client = Some(Arc::new(TimedClient { inner: client.clone(), end }));
        }
        next
    }
}

impl TimedClient {
    /// 每条线路最多五秒，且不超过全部剩余预算。
    fn request(&self, original: &HttpRequest) -> Result<HttpRequest, NetError> {
        let remaining = self.end.saturating_duration_since(Instant::now());
        let limit = if original.timeout_ms == 0 { 5000 } else { original.timeout_ms.min(5000) };
        let timeout_ms = remaining.min(Duration::from_millis(limit)).as_millis() as u64;
        if timeout_ms == 0 { return Err(NetError::Timeout(0)); }
        Ok(HttpRequest { timeout_ms, ..original.clone() })
    }
}

impl HttpClient for TimedClient {
    /// 截止后拒绝晚到响应。
    fn send(&self, request: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        cancel.check()?;
        let bounded = self.request(request)?;
        let response = self.inner.send(&bounded, cancel)?;
        cancel.check()?;
        if Instant::now() >= self.end { return Err(NetError::Timeout(bounded.timeout_ms)); }
        Ok(response)
    }

    /// 授权请求保留单跳语义，并共用截止时间。
    fn send_once(&self, request: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        cancel.check()?;
        let bounded = self.request(request)?;
        let response = self.inner.send_once(&bounded,cancel)?;
        cancel.check()?;
        if Instant::now() >= self.end { return Err(NetError::Timeout(bounded.timeout_ms)); }
        Ok(response)
    }

    /// 流式请求也限定同一截止时间。
    fn send_stream(&self, request: &HttpRequest, cancel: &CancelToken) -> Result<SseStream, NetError> {
        self.inner.send_stream(&self.request(request)?, cancel)
    }
}
