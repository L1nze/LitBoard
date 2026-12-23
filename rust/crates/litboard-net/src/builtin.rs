//! 内置 HTTPS 请求逐跳核验域名，直连时仅额外接受 TUN 映射，代理只转发固定目标。
#![forbid(unsafe_code)]

use crate::{UrlPolicy, is_public_ip, validate_url};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

const HOSTS: &[&str] = &[
    "translate.volcengine.com", "translate.googleapis.com", "transmart.qq.com",
    "dict.cnki.net", "api.mymemory.translated.net", "paddle-model-ecology.bj.bcebos.com",
    "github.com", "api.github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com",
];

/// 限定内置服务域名、协议与端口。
fn trusted_host(url: &str) -> Result<String, String> {
    let parsed = validate_url(url, UrlPolicy::PublicHttpsOnly).map_err(|_| "无效的服务地址")?;
    let authority = url.strip_prefix("https://").and_then(|s| s.split(['/', '?']).next());
    if !HOSTS.contains(&parsed.host.as_str()) || !matches!(parsed.port, None | Some(443))
        || authority != Some(parsed.host_key().as_str()) || url.contains(['\\', '#'])
        || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("非内置 HTTPS 服务".into());
    }
    Ok(parsed.host)
}

/// 只对已核实的内置域名接受基准测试网段。
fn allowed(host: &str, ip: IpAddr) -> bool {
    is_public_ip(ip) || (HOSTS.contains(&host)
        && matches!(ip, IpAddr::V4(v4) if matches!(v4.octets(), [198, 18 | 19, _, _])))
}

/// 在实际连接处检查全部解析结果。
fn resolve(host: &str, addr: &str) -> std::io::Result<Vec<SocketAddr>> {
    let ips: Vec<_> = addr.to_socket_addrs()?.collect();
    if addr != format!("{host}:443") || ips.is_empty() || ips.iter().any(|a| !allowed(host, a.ip())) {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "拒绝非公网地址"));
    }
    Ok(ips)
}

/// 仅返回绑定已验证目标的单跳请求。
pub fn builtin_request(method: &str, url: &str, seconds: u64) -> Result<ureq::Request, String> {
    let host = trusted_host(url)?;
    let builder = ureq::AgentBuilder::new().try_proxy_from_env(false).redirects(0)
        .timeout(Duration::from_secs(seconds)).timeout_connect(Duration::from_secs(seconds.min(15)))
        .user_agent(concat!("LitBoard/", env!("CARGO_PKG_VERSION")));
    // CONNECT 和 SOCKS5 由代理解析目标，套接字连接的是用户配置的代理本身。
    let builder = match proxy_for(&host, |key| std::env::var(key).ok(), system_proxy)? {
        Some(proxy) => builder.proxy(proxy),
        None => builder.resolver(move |addr: &str| resolve(&host, addr)),
    };
    Ok(builder.build().request(method, url))
}

/// 查询当前用户的静态系统代理。
#[cfg(windows)]
fn system_proxy() -> Option<(String, String)> {
    let key = windows_registry::CURRENT_USER.open(
        r"Software\Microsoft\Windows\CurrentVersion\Internet Settings").ok()?;
    if key.get_u32("ProxyEnable").ok()? != 1 { return None; }
    Some((key.get_string("ProxyServer").ok()?, key.get_string("ProxyOverride").unwrap_or_default()))
}

/// 非 Windows 平台只读环境变量。
#[cfg(not(windows))]
fn system_proxy() -> Option<(String, String)> { None }

/// 解析统一或分协议代理，优先 HTTPS。
fn server(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_end_matches(';');
    if raw.is_empty() { return None; }
    for scheme in ["https", "socks", "http"] {
        for item in raw.split(';').map(str::trim) {
            if let Some((key, addr)) = item.split_once('=')
                && key.trim().eq_ignore_ascii_case(scheme) && !addr.trim().is_empty() {
                let addr = addr.trim();
                return Some(if scheme == "socks" && !addr.contains("://") {
                    format!("socks5://{addr}")
                } else { addr.to_owned() });
            }
        }
    }
    (!raw.contains('=') || raw.contains("://")).then(|| raw.to_owned())
}

/// 匹配系统通配符和环境变量域名后缀。
fn bypass(host: &str, list: &str, env: bool) -> bool {
    list.split([',', ';']).any(|part| {
        let lower = part.trim().to_ascii_lowercase();
        let rule = lower.strip_prefix("https://").unwrap_or(&lower);
        let rule = rule.strip_suffix(":443").unwrap_or(rule);
        if rule == "<local>" { return !host.contains('.'); }
        if rule.is_empty() { return false; }
        let suffix = rule.trim_start_matches('.');
        if env && (host == suffix || host.ends_with(&format!(".{suffix}"))) { return true; }
        let pattern = regex::escape(rule).replace(r"\*", ".*").replace(r"\?", ".");
        regex::Regex::new(&format!("^{pattern}$")).is_ok_and(|r| r.is_match(host))
    })
}

/// 按主机应用环境变量和系统绕过规则。
fn proxy_for(host: &str, read: impl Fn(&str) -> Option<String>,
    system: impl FnOnce() -> Option<(String, String)>) -> Result<Option<ureq::Proxy>, String> {
    let var = |name: &str| read(name).filter(|s| !s.trim().is_empty())
        .or_else(|| read(&name.to_ascii_lowercase()).filter(|s| !s.trim().is_empty()));
    if var("NO_PROXY").is_some_and(|s| bypass(host, &s, true)) { return Ok(None); }
    let raw = ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"].into_iter().find_map(var)
        .or_else(|| system().and_then(|(s, skip)| (!bypass(host, &skip, false)).then(|| server(&s)).flatten()));
    raw.map(|value| {
        let value = value.trim().replacen("socks5h://", "socks5://", 1);
        ureq::Proxy::new(value).map_err(|_| "代理配置无效，请检查代理协议和地址".to_owned())
    }).transpose()
}

/// 验证假地址只开放给指定 HTTPS 域名。
#[test]
fn fake_ip_is_scoped() {
    let host = trusted_host("https://translate.volcengine.com/crx/translate/v1/").unwrap();
    for ip in ["198.18.0.1", "198.19.255.254"] {
        assert!(allowed(&host, ip.parse().unwrap()));
        assert!(!allowed("untrusted.org", ip.parse().unwrap()));
        assert!(trusted_host(&format!("https://{ip}/")).is_err());
    }
    for ip in ["127.0.0.1", "10.1.2.3", "172.16.1.2", "192.168.1.1", "169.254.1.1", "fd00::1", "fe80::1"] {
        assert!(!allowed(&host, ip.parse().unwrap()));
    }
    for url in ["https://api.github.com.evil.com", "https://api.github.com:444",
        "http://api.github.com", "https://[api.github.com]/", "https://evil.com@api.github.com/"] {
        assert!(trusted_host(url).is_err());
    }
}

/// 验证环境优先级、系统配置和通配符绕过。
#[test]
fn proxy_rules() {
    let host = "api.github.com";
    assert_eq!(server("http=x:8080;https=127.0.0.1:7890").unwrap(), "127.0.0.1:7890");
    assert_eq!(server("socks=localhost:1080").unwrap(), "socks5://localhost:1080");
    let sys = || Some(("127.0.0.1:7890".into(), "<local>;*.GitHub.com;foo".into()));
    assert!(proxy_for(host, |_| None, sys).unwrap().is_none());
    assert!(proxy_for("dict.cnki.net", |_| None, sys).unwrap().is_some());
    assert!(!bypass("notgithub.com", "github.com", true));
    assert!(bypass(host, ".github.com:443", true));
    assert!(!bypass(host, "*.github.com:80", false));
    for var in ["HTTPS_PROXY", "http_proxy", "ALL_PROXY"] {
        let read = |k: &str| (k == var).then(|| "socks5h://127.0.0.1:1080".into());
        assert!(proxy_for(host, read, sys).unwrap().is_some());
    }
    let read = |k: &str| (k == "NO_PROXY").then(|| "example.com,github.com".into());
    assert!(proxy_for(host, read, || panic!()).unwrap().is_none());
}
