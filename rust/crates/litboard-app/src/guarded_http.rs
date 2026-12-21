//! 更新与向量服务共用的单跳网络访问控制。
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
    ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(seconds))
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
