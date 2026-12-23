//! 分离内置翻译、更新与自定义端点的单跳网络访问。
#![forbid(unsafe_code)]
use litboard_net::{ParsedUrl, UrlPolicy, is_public_ip, validate_url};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

/// 严格校验地址，回环模式仅接受显式本机地址。
pub(crate) fn target(url: &str, local: bool) -> Result<ParsedUrl, String> {
    let policy = if local { UrlPolicy::HttpsOrLocalhost } else { UrlPolicy::PublicHttpsOnly };
    let parsed = validate_url(url, policy).map_err(|_| "地址被安全策略拒绝")?;
    if url.contains(['\\', '#']) || url.chars().any(|c| c.is_control() || c.is_whitespace())
        || !parsed.host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
        || (local && parsed.host != "127.0.0.1") {
        return Err("地址不符合网络安全策略".into());
    }
    Ok(parsed)
}

/// 在套接字解析处检查全部地址，禁止隐式重定向。
pub(crate) fn client(local: bool, seconds: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().try_proxy_from_env(false).redirects(0).timeout(Duration::from_secs(seconds))
        .user_agent(concat!("LitBoard/", env!("CARGO_PKG_VERSION")))
        .resolver(move |addr: &str| {
            let addresses: Vec<SocketAddr> = addr.to_socket_addrs()?.collect();
            let allowed = |sa: &SocketAddr| if local { sa.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST) }
                else { is_public_ip(sa.ip()) };
            if addresses.is_empty() || !addresses.iter().all(allowed) {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "拒绝非公网地址"));
            }
            Ok(addresses)
        }).build()
}

use litboard_integrations::{HttpRequest, HttpResponse, HttpTransport, IntegrationError};

/// 翻译端点与测试探针共用单跳传输。
pub(crate) struct TranslationTransport {
    pub local: bool,
    pub builtin: bool,
    pub cancel: Option<litboard_net::CancelToken>,
}

impl HttpTransport for TranslationTransport {
    /// 仅内置翻译允许系统代理和隧道。
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, IntegrationError> {
        if let Some(cancel) = &self.cancel {
            cancel.check().map_err(|e| IntegrationError::Http(e.to_string()))?;
        }
        let mut req = if self.builtin {
            litboard_net::builtin_request(&request.method, &request.url, 12).map_err(IntegrationError::Http)?
        } else {
            target(&request.url, self.local).map_err(IntegrationError::Http)?;
            client(self.local, 12).request(&request.method, &request.url)
        };
        for (k, v) in &request.headers { req = req.set(k, v); }
        let outcome = if request.method == "GET" { req.call() } else { req.send_bytes(&request.body) };
        let resp = match outcome {
            Ok(resp) | Err(ureq::Error::Status(_, resp)) => resp,
            Err(ureq::Error::Transport(err)) => return Err(IntegrationError::Http(err.kind().to_string())),
        };
        let status = resp.status();
        let mut body = Vec::new();
        use std::io::Read;
        resp.into_reader().take(4_194_305).read_to_end(&mut body)
            .map_err(|e| IntegrationError::Http(e.to_string()))?;
        if body.len() > 4_194_304 { return Err(IntegrationError::Http("翻译响应过大".into())); }
        Ok(HttpResponse { status, headers: Default::default(), body })
    }
}
