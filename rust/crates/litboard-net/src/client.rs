//! 可扩展 HTTP/SSE 客户端抽象、安全封装（SSRF/重定向/节流/退避）与可测内存桩。

use crate::cancel::{CancelToken, Clock, TimeoutGuard};
use crate::error::NetError;
use crate::throttle::{HostThrottle, parse_retry_after_secs};
pub use crate::types::{HttpMethod, HttpRequest, HttpResponse, SseStream, SseStreamMeta};
use crate::url::{ParsedUrl, UrlPolicy, is_public_ip, resolve_redirect, validate_url};
use crate::whitelist::HostWhitelist;
use std::net::IpAddr;
use std::sync::Arc;

/// DNS 解析器抽象，用于固定 IP 与防范 DNS rebinding。
pub trait DnsResolver: Send + Sync {
    /// 解析主机名为全部关联 IP 地址。
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, NetError>;
}

/// 可扩展 HTTP 客户端抽象（避免在核心 crate 耦合原生 OpenSSL 后端）。
pub trait HttpClient: Send + Sync {
    /// 执行单次非流式 HTTP 请求。
    fn send(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError>;

    /// 执行流式 SSE 请求。
    fn send_stream(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<SseStream, NetError>;

    /// 执行流式 SSE 请求并逐行实时回调（默认实现回放 `send_stream` 以兼容内存桩）。
    fn send_stream_lines(
        &self,
        req: &HttpRequest,
        cancel: &CancelToken,
        on_line: &mut dyn FnMut(&str) -> Result<(), NetError>,
    ) -> Result<SseStreamMeta, NetError> {
        let stream = self.send_stream(req, cancel)?;
        if !(200..300).contains(&stream.status) {
            return Ok(SseStreamMeta { status: stream.status, headers: stream.headers });
        }
        for line in &stream.lines {
            cancel.check()?;
            on_line(line)?;
        }
        Ok(SseStreamMeta { status: stream.status, headers: stream.headers })
    }
}

/// 安全 HTTP 客户端配置。
#[derive(Debug, Clone)]
pub struct SafeHttpConfig {
    /// URL 协议与本机豁免策略。
    pub url_policy: UrlPolicy,
    /// 可选主机白名单。
    pub whitelist: Option<HostWhitelist>,
    /// 最大重定向跳转次数（默认 5）。
    pub max_redirects: usize,
    /// 最大允许响应字节数（默认 80 MiB）。
    pub max_bytes: usize,
    /// 默认超时毫秒数（默认 20 秒）。
    pub default_timeout_ms: u64,
    /// 最大重试次数（默认 2 次，即最多 3 次尝试）。
    pub max_retries: usize,
}

impl Default for SafeHttpConfig {
    fn default() -> Self {
        Self {
            url_policy: UrlPolicy::PublicHttpsOnly,
            whitelist: None,
            max_redirects: 5,
            max_bytes: 80 * 1024 * 1024,
            default_timeout_ms: 20_000,
            max_retries: 2,
        }
    }
}

/// 带安全校验、DNS 复核、重定向跟踪、节流和重试退避的 HTTP 封装。
pub struct SafeHttpClient<C, D> {
    inner: C,
    dns: D,
    throttle: HostThrottle,
    clock: Arc<dyn Clock>,
    config: SafeHttpConfig,
}

impl<C: HttpClient, D: DnsResolver> SafeHttpClient<C, D> {
    /// 创建安全 HTTP 客户端包装器。
    pub fn new(
        inner: C,
        dns: D,
        throttle: HostThrottle,
        clock: Arc<dyn Clock>,
        config: SafeHttpConfig,
    ) -> Self {
        Self { inner, dns, throttle, clock, config }
    }

    /// 校验目标 URL、白名单与 DNS 解析结果，返回合法解析结构。
    pub fn verify_target(&self, raw_url: &str) -> Result<ParsedUrl, NetError> {
        let parsed = validate_url(raw_url, self.config.url_policy)?;
        if let Some(wl) = &self.config.whitelist {
            wl.check(&parsed.host)?;
        }
        self.verify_dns(&parsed)?;
        Ok(parsed)
    }

    /// 复核 DNS 解析的所有地址，防止公网域名重绑定到私网或回环 IP。
    fn verify_dns(&self, parsed: &ParsedUrl) -> Result<(), NetError> {
        if parsed.host.parse::<IpAddr>().is_ok() {
            return Ok(());
        }
        let allow_local = self.config.url_policy == UrlPolicy::HttpsOrLocalhost
            && crate::url::is_localhost_name(&parsed.host);
        if allow_local {
            return Ok(());
        }
        let addrs = self.dns.resolve(&parsed.host)?;
        if addrs.is_empty() {
            return Err(NetError::Transport(format!("DNS 未返回有效地址：{}", parsed.host)));
        }
        for ip in addrs {
            if !is_public_ip(ip) {
                return Err(NetError::BlockedIp(ip.to_string()));
            }
        }
        Ok(())
    }

    /// 执行一次经安全校验、重定向跟随和有限重试的请求。
    pub fn execute(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        let timeout = if req.timeout_ms > 0 { req.timeout_ms } else { self.config.default_timeout_ms };
        let guard = TimeoutGuard::start(self.clock.as_ref(), timeout);
        let mut attempt = 0usize;
        loop {
            cancel.check()?;
            guard.check(self.clock.as_ref())?;
            match self.send_with_redirects(req, cancel, &guard) {
                Ok(resp) => return Ok(resp),
                Err(err) if err.is_retryable() && attempt < self.config.max_retries => {
                    attempt += 1;
                    let delay_ms = err
                        .retry_after_secs()
                        .map(|s| s.saturating_mul(1000))
                        .unwrap_or_else(|| 500u64.saturating_mul(1u64 << attempt));
                    self.clock.sleep_ms(delay_ms, cancel)?;
                }
                Err(err) => return Err(err),
            }
        }
    }

    /// 执行单次流式 SSE 请求，发送前完成安全校验与主机节流。
    pub fn execute_stream(
        &self,
        req: &HttpRequest,
        cancel: &CancelToken,
    ) -> Result<SseStream, NetError> {
        cancel.check()?;
        let parsed = self.verify_target(&req.url)?;
        let _permit = self.throttle.acquire(&parsed.host_key(), self.clock.as_ref(), cancel)?;
        self.inner.send_stream(req, cancel)
    }

    /// 执行流式 SSE 请求并逐行实时回调，发送前完成安全校验与主机节流。
    pub fn execute_stream_lines(
        &self,
        req: &HttpRequest,
        cancel: &CancelToken,
        on_line: &mut dyn FnMut(&str) -> Result<(), NetError>,
    ) -> Result<SseStreamMeta, NetError> {
        cancel.check()?;
        let parsed = self.verify_target(&req.url)?;
        let _permit = self.throttle.acquire(&parsed.host_key(), self.clock.as_ref(), cancel)?;
        self.inner.send_stream_lines(req, cancel, on_line)
    }

    /// 逐跳验证重定向目标并检查响应体积与限流错误。
    fn send_with_redirects(
        &self,
        req: &HttpRequest,
        cancel: &CancelToken,
        guard: &TimeoutGuard,
    ) -> Result<HttpResponse, NetError> {
        let mut current = req.clone();
        for hop in 0..=self.config.max_redirects {
            let parsed = self.verify_target(&current.url)?;
            let _permit = self.throttle.acquire(&parsed.host_key(), self.clock.as_ref(), cancel)?;
            guard.check(self.clock.as_ref())?;
            let resp = self.inner.send(&current, cancel)?;
            if resp.body.len() > self.config.max_bytes {
                return Err(NetError::BodyTooLarge {
                    max_bytes: self.config.max_bytes,
                    actual_bytes: resp.body.len(),
                });
            }
            if (300..400).contains(&resp.status) {
                let Some(loc) = resp.header("location") else { return Ok(resp) };
                if hop == self.config.max_redirects {
                    return Err(NetError::TooManyRedirects(self.config.max_redirects));
                }
                let next_url = resolve_redirect(&parsed, loc)?;
                if let Ok(next_parsed) = crate::url::parse_url(&next_url)
                    && (next_parsed.host != parsed.host || next_parsed.port != parsed.port)
                {
                    current.headers.retain(|k, _| {
                        !k.eq_ignore_ascii_case("authorization")
                            && !k.eq_ignore_ascii_case("cookie")
                            && !k.eq_ignore_ascii_case("x-api-key")
                    });
                }
                if matches!(resp.status, 301..=303) && current.method == HttpMethod::Post {
                    current.method = HttpMethod::Get;
                    current.body = None;
                }
                current.url = next_url;
                continue;
            }
            return self.check_response_status(&parsed.host_key(), resp);
        }
        Err(NetError::TooManyRedirects(self.config.max_redirects))
    }

    /// 处理非 2xx 状态并在长周期 429 时写入主机冷却。
    fn check_response_status(&self, host: &str, resp: HttpResponse) -> Result<HttpResponse, NetError> {
        if resp.is_success() {
            return Ok(resp);
        }
        let retry_after = parse_retry_after_secs(&resp.headers);
        if resp.status == 429
            && let Some(quota_err) =
                self.throttle.record_rate_limit(host, retry_after, self.clock.now_ms())
        {
            return Err(quota_err);
        }
        let snippet: String = resp.text().chars().take(300).collect();
        Err(NetError::HttpStatus { status: resp.status, retry_after_secs: retry_after, body_snippet: snippet })
    }
}
