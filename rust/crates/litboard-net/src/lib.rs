//! LitBoard 安全网络层：URL 与 SSRF 校验、白名单、主机节流、取消令牌与可扩展 HTTP/SSE 抽象。

#![forbid(unsafe_code)]

mod builtin;
mod builtin_doh;
pub use builtin::{builtin_request, builtin_request_direct, builtin_uses_proxy, is_builtin_url};
pub mod cancel;
pub mod client;
pub mod error;
pub mod http_live;
mod http_live_io;
pub mod mock;
pub mod throttle;
pub mod types;
pub mod url;
pub mod whitelist;

pub use cancel::{CancelToken, Clock, MockClock, SystemClock, TimeoutGuard};
pub use client::{
    DnsResolver, HttpClient, HttpMethod, HttpRequest, HttpResponse, SafeHttpClient,
    SafeHttpConfig, SseStream, SseStreamMeta,
};
pub use error::{NetError, TestErrorCode};
pub use http_live::{LiveHttpClient, SystemDnsResolver};
pub use mock::{MockDnsResolver, MockHttpClient};
pub use throttle::{HostThrottle, HostThrottlePolicy, ThrottlePermit, parse_retry_after_secs};
pub use url::{ParsedUrl, UrlPolicy, is_public_ip, parse_url, resolve_redirect, validate_url};
pub use whitelist::HostWhitelist;
