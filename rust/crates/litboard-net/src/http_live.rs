//! 纯 Rust 真实 HTTPS/SSE 客户端（基于 ureq + rustls，支持 SSRF 防护、跨源头剥离、429 冷却与取消中断）。

use crate::cancel::{CancelToken, Clock, SystemClock, TimeoutGuard};
use crate::client::{DnsResolver, HttpClient, SafeHttpConfig};
use crate::error::NetError;
use crate::http_live_io::{
    advance_redirect, collect_headers, dispatch_request_cancellable, find_header,
    read_bounded_bytes, read_sse_lines,
};
use crate::throttle::{HostThrottle, HostThrottlePolicy, parse_retry_after_secs};
use crate::types::{HttpRequest, HttpResponse, SseStream, SseStreamMeta};
use crate::url::{ParsedUrl, UrlPolicy, is_localhost_name, is_public_ip, validate_url};
use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// 默认连接超时（毫秒）。
const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 15_000;
/// 默认请求体写入超时（毫秒）。
const DEFAULT_WRITE_TIMEOUT_MS: u64 = 30_000;
/// 默认单次读超时下限（毫秒），避免慢首包或思考模型被误判超时。
const MIN_READ_TIMEOUT_MS: u64 = 30_000;
/// 错误响应摘要读取上限（字节）。
const ERROR_SNIPPET_BYTES: usize = 4096;

/// 使用操作系统标准库解析 DNS 的真实解析器。
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemDnsResolver;

impl DnsResolver for SystemDnsResolver {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, NetError> {
        let addrs = (host, 0)
            .to_socket_addrs()
            .map_err(|e| NetError::Transport(format!("DNS 解析失败（{host}）：{e}")))?;
        Ok(addrs.map(|sa| sa.ip()).collect())
    }
}

/// 纯 Rust 真实 HTTP/HTTPS 与逐行 SSE 客户端（无 tokio 运行时）。
#[derive(Clone)]
pub struct LiveHttpClient {
    agent: ureq::Agent,
    dns: Arc<dyn DnsResolver>,
    throttle: HostThrottle,
    clock: Arc<dyn Clock>,
    config: SafeHttpConfig,
    manual_redirects: bool,
}

impl LiveHttpClient {
    /// 按指定安全策略创建真实 HTTP 客户端（禁用自动重定向以便逐跳复核 SSRF）。
    pub fn new(config: SafeHttpConfig) -> Self {
        let throttle = HostThrottle::new(HostThrottlePolicy { concurrency: 4, min_interval_ms: 0 });
        Self::with_components(config, Arc::new(SystemDnsResolver), throttle, Arc::new(SystemClock))
    }

    /// 创建面向多服务商 LLM 对话的默认客户端（放行 HTTPS 与本机 localhost 模型服务）。
    pub fn for_llm() -> Self {
        Self::new(SafeHttpConfig {
            url_policy: UrlPolicy::HttpsOrLocalhost,
            default_timeout_ms: 120_000,
            ..SafeHttpConfig::default()
        })
    }

    /// 公网下载仅发一跳，由来源解析器决定下一步。
    pub fn for_downloads() -> Self {
        Self::new(SafeHttpConfig::default()).with_manual_redirects()
    }

    /// 将 3xx 和 Location 返回给调用方，不读取响应体。
    pub fn with_manual_redirects(mut self) -> Self {
        self.manual_redirects = true;
        self
    }

    /// 配置解析器、节流器与时钟。
    pub fn with_components(
        config: SafeHttpConfig,
        dns: Arc<dyn DnsResolver>,
        throttle: HostThrottle,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let read_ms = config.default_timeout_ms.max(MIN_READ_TIMEOUT_MS);
        let policy = config.url_policy;
        let agent = ureq::AgentBuilder::new()
            .resolver(move |addr: &str| connection_addresses(addr, policy))
            .redirects(0)
            .timeout_connect(Duration::from_millis(DEFAULT_CONNECT_TIMEOUT_MS))
            .timeout_write(Duration::from_millis(DEFAULT_WRITE_TIMEOUT_MS))
            .timeout_read(Duration::from_millis(read_ms))
            .build();
        Self { agent, dns, throttle, clock, config, manual_redirects: false }
    }

    /// 校验目标 URL、白名单与 DNS 公网地址，防范 SSRF 与 DNS rebinding。
    pub fn verify_target(&self, raw_url: &str) -> Result<ParsedUrl, NetError> {
        let parsed = validate_url(raw_url, self.config.url_policy)?;
        if let Some(wl) = &self.config.whitelist {
            wl.check(&parsed.host)?;
        }
        if parsed.host.parse::<IpAddr>().is_ok() {
            return Ok(parsed);
        }
        let allow_local =
            self.config.url_policy == UrlPolicy::HttpsOrLocalhost && is_localhost_name(&parsed.host);
        if allow_local {
            return Ok(parsed);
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
        Ok(parsed)
    }

    /// 执行含逐跳安全重定向的底层调用，返回最终响应、主机键及响应头。
    fn open_response(
        &self,
        req: &HttpRequest,
        cancel: &CancelToken,
        guard: &TimeoutGuard,
    ) -> Result<(ureq::Response, String, HashMap<String, String>), NetError> {
        let mut current = req.clone();
        for hop in 0..=self.config.max_redirects {
            cancel.check()?;
            guard.check(self.clock.as_ref())?;
            let parsed = self.verify_target(&current.url)?;
            let host_key = parsed.host_key();
            let _permit = self.throttle.acquire(&host_key, self.clock.as_ref(), cancel)?;
            let resp = self.dispatch_once(&current, cancel, guard)?;
            let status = resp.status();
            let headers = collect_headers(&resp);
            if !self.manual_redirects && (300..400).contains(&status) {
                let Some(loc) = find_header(&headers, "location") else {
                    return Ok((resp, host_key, headers));
                };
                if hop == self.config.max_redirects {
                    return Err(NetError::TooManyRedirects(self.config.max_redirects));
                }
                advance_redirect(&mut current, &parsed, loc, status)?;
                continue;
            }
            return Ok((resp, host_key, headers));
        }
        Err(NetError::TooManyRedirects(self.config.max_redirects))
    }

    /// 通过 `ureq` 发出单跳请求（支持慢首包完整超时与 `CancelToken` 及时中断）。
    fn dispatch_once(
        &self,
        req: &HttpRequest,
        cancel: &CancelToken,
        guard: &TimeoutGuard,
    ) -> Result<ureq::Response, NetError> {
        dispatch_request_cancellable(self.agent.clone(), req, cancel, self.clock.as_ref(), guard)
    }

    /// 检查非 2xx 状态码、触发 429 长冷却门禁并生成结构化网络错误。
    fn handle_error_status(
        &self,
        host_key: &str,
        status: u16,
        headers: &HashMap<String, String>,
        reader: Box<dyn Read + Send + Sync>,
        cancel: &CancelToken,
        guard: &TimeoutGuard,
    ) -> NetError {
        let retry_after = parse_retry_after_secs(headers);
        if status == 429
            && let Some(quota_err) =
                self.throttle.record_rate_limit(host_key, retry_after, self.clock.now_ms())
        {
            return quota_err;
        }
        let body = read_bounded_bytes(reader, ERROR_SNIPPET_BYTES, cancel, self.clock.as_ref(), guard)
            .unwrap_or_default();
        let snippet: String = String::from_utf8_lossy(&body).chars().take(300).collect();
        NetError::HttpStatus { status, retry_after_secs: retry_after, body_snippet: snippet }
    }
}

impl HttpClient for LiveHttpClient {
    /// 发送单次HTTP请求并将重定向响应交给调用方。
    fn send_once(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        self.clone().with_manual_redirects().send(req, cancel)
    }

    /// 在超时及大小限制下发送HTTP请求并读取响应。
    fn send(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        let timeout = if req.timeout_ms > 0 { req.timeout_ms } else { self.config.default_timeout_ms };
        let guard = TimeoutGuard::start(self.clock.as_ref(), timeout);
        let (resp, host_key, headers) = self.open_response(req, cancel, &guard)?;
        let status = resp.status();
        if self.manual_redirects && (300..400).contains(&status) {
            cancel.check()?;
            return Ok(HttpResponse { status, headers, body: Vec::new() });
        }
        let reader = resp.into_reader();
        if !(200..300).contains(&status) {
            return Err(self.handle_error_status(&host_key, status, &headers, reader, cancel, &guard));
        }
        let body = read_bounded_bytes(reader, self.config.max_bytes, cancel, self.clock.as_ref(), &guard)?;
        Ok(HttpResponse { status, headers, body })
    }

    fn send_stream(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<SseStream, NetError> {
        let mut lines = Vec::new();
        let meta = self.send_stream_lines(req, cancel, &mut |line| {
            lines.push(line.to_string());
            Ok(())
        })?;
        Ok(SseStream { status: meta.status, headers: meta.headers, lines })
    }

    fn send_stream_lines(
        &self,
        req: &HttpRequest,
        cancel: &CancelToken,
        on_line: &mut dyn FnMut(&str) -> Result<(), NetError>,
    ) -> Result<SseStreamMeta, NetError> {
        let timeout = if req.timeout_ms > 0 { req.timeout_ms } else { self.config.default_timeout_ms };
        let guard = TimeoutGuard::start(self.clock.as_ref(), timeout);
        let (resp, host_key, headers) = self.open_response(req, cancel, &guard)?;
        let status = resp.status();
        let reader = resp.into_reader();
        if !(200..300).contains(&status) {
            return Err(self.handle_error_status(&host_key, status, &headers, reader, cancel, &guard));
        }
        read_sse_lines(reader, cancel, self.clock.as_ref(), &guard, on_line)?;
        Ok(SseStreamMeta { status, headers })
    }
}

/// 连接时复核实际地址，阻止二次解析转向内网。
fn connection_addresses(addr: &str, policy: UrlPolicy) -> std::io::Result<Vec<std::net::SocketAddr>> {
    let addresses: Vec<_> = addr.to_socket_addrs()?.collect();
    let host = addr.rsplit_once(':').map_or(addr, |(host, _)| host).trim_matches(['[', ']']);
    let local = policy == UrlPolicy::HttpsOrLocalhost && is_localhost_name(host);
    if addresses.is_empty() || !addresses.iter().all(|a| is_public_ip(a.ip()) || (local && a.ip().is_loopback())) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    Ok(addresses)
}

/// 回环只允许显式本机模式。
#[test]
fn restrict_socket_addresses() {
    assert!(connection_addresses("127.0.0.1:443", UrlPolicy::PublicHttpsOnly).is_err());
    assert!(connection_addresses("127.0.0.1:443", UrlPolicy::HttpsOrLocalhost).is_ok());
    assert!(connection_addresses("192.168.1.2:80", UrlPolicy::HttpsOrLocalhost).is_err());
}
