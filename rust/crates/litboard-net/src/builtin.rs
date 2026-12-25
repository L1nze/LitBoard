//! 内置 HTTPS 请求逐跳核验域名，直连时仅额外接受 TUN 映射，代理只转发固定目标。
#![forbid(unsafe_code)]

use crate::builtin_doh;
use crate::{UrlPolicy, is_public_ip, validate_url};
use std::io::{self, ErrorKind};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

const HOSTS: &[&str] = &[
    "translate.volcengine.com", "translate.googleapis.com", "transmart.qq.com",
    "dict.cnki.net", "api.mymemory.translated.net", "paddle-model-ecology.bj.bcebos.com",
    "github.com", "api.github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com",
    "api.crossref.org", "api.openalex.org", "api.semanticscholar.org",
    "eutils.ncbi.nlm.nih.gov", "openlibrary.org",
    "api.scigreat.com", "open.scigreat.com", "www.easyscholar.cc",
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

/// 只对已核实的内置域名接受常见 TUN Fake-IP 网段。
fn allowed(host: &str, ip: IpAddr) -> bool {
    is_public_ip(ip) || (HOSTS.contains(&host) && is_tun_fake_ip(ip))
}

/// 识别 TUN 代理使用的 IPv4 198.18/15 与 IPv6 fc00::/18 网段。
fn is_tun_fake_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => matches!(v4.octets(), [198, 18 | 19, _, _]),
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            seg[0] == 0xfc00 && seg[1] < 0x4000
        }
    }
}

/// 优先保留公网与 IPv4 合法地址，全部失效时回退 DoH。
fn resolve_with(
    host: &str,
    addr: &str,
    lookup: impl FnOnce(&str) -> io::Result<Vec<SocketAddr>>,
    doh: impl FnOnce(&str) -> Vec<SocketAddr>,
) -> io::Result<Vec<SocketAddr>> {
    if addr != format!("{host}:443") {
        return Err(io::Error::new(ErrorKind::PermissionDenied, "拒绝非内置目标端口"));
    }
    let (mut valid, had_blocked, sys_err) = match lookup(addr) {
        Ok(ips) => {
            let total = ips.len();
            let ok: Vec<_> = ips.into_iter().filter(|a| allowed(host, a.ip())).collect();
            (ok, total > 0, None)
        }
        Err(err) => (Vec::new(), false, Some(err)),
    };
    if !valid.is_empty() {
        valid.sort_by_key(|a| (!is_public_ip(a.ip()), a.is_ipv6()));
        return Ok(valid);
    }
    let fallback: Vec<_> = doh(host).into_iter().filter(|a| is_public_ip(a.ip())).collect();
    if !fallback.is_empty() { return Ok(fallback); }
    if had_blocked {
        return Err(io::Error::new(ErrorKind::PermissionDenied, "DNS 返回非公网地址"));
    }
    Err(sys_err.unwrap_or_else(|| io::Error::new(ErrorKind::NotFound, "DNS 未返回有效地址")))
}

/// 在实际连接处过滤合法地址并按需触发 DoH 兜底。
fn resolve(host: &str, addr: &str) -> io::Result<Vec<SocketAddr>> {
    resolve_with(host, addr, |a| a.to_socket_addrs().map(Iterator::collect), builtin_doh::resolve_public_ips)
}

/// 构建带超时与固定 User-Agent 的单跳客户端构造器。
fn base_builder(seconds: u64) -> ureq::AgentBuilder {
    ureq::AgentBuilder::new().try_proxy_from_env(false).redirects(0)
        .timeout(Duration::from_secs(seconds)).timeout_connect(Duration::from_secs(seconds.min(15)))
        .user_agent(concat!("LitBoard/", env!("CARGO_PKG_VERSION")))
}

/// 仅返回绑定已验证目标的单跳请求（按需走系统代理）。
pub fn builtin_request(method: &str, url: &str, seconds: u64) -> Result<ureq::Request, String> {
    let host = trusted_host(url)?;
    // CONNECT 和 SOCKS5 由代理解析目标，套接字连接的是用户配置的代理本身。
    let builder = match proxy_for(&host, |key| std::env::var(key).ok(), system_proxy)? {
        Some(proxy) => base_builder(seconds).proxy(proxy),
        None => base_builder(seconds).resolver(move |addr: &str| resolve(&host, addr)),
    };
    Ok(builder.build().request(method, url))
}

/// 仅返回直连已验证目标的单跳请求（跳过代理并启用 DoH 兜底）。
pub fn builtin_request_direct(method: &str, url: &str, seconds: u64) -> Result<ureq::Request, String> {
    let host = trusted_host(url)?;
    let agent = base_builder(seconds).resolver(move |addr: &str| resolve(&host, addr)).build();
    Ok(agent.request(method, url))
}

/// 判断 URL 是否属于内置白名单 HTTPS 服务。
pub fn is_builtin_url(url: &str) -> bool { trusted_host(url).is_ok() }

/// 判断当前环境和系统配置下，内置请求是否会走代理。
pub fn builtin_uses_proxy(url: &str) -> bool {
    let Ok(host) = trusted_host(url) else { return false; };
    matches!(proxy_for(&host, |key| std::env::var(key).ok(), system_proxy), Ok(Some(_)))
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

/// 规范化代理协议大小写、socks5h 及本地 https 误配。
fn normalize_proxy(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let Some((scheme, rest)) = trimmed.split_once("://") else { return trimmed.to_owned(); };
    let lower = scheme.to_ascii_lowercase();
    let mapped = match lower.as_str() {
        "socks5h" => "socks5",
        "https" if is_local_proxy_authority(rest) => "http",
        other => other,
    };
    format!("{mapped}://{rest}")
}

/// 严格判断代理主机是否精确指向本机环回地址（防 `localhost.evil.com` / `@` 绕过）。
fn is_local_proxy_authority(rest: &str) -> bool {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host_port = authority.rsplit('@').next().unwrap_or(authority).to_ascii_lowercase();
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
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
        ureq::Proxy::new(normalize_proxy(&value)).map_err(|_| "代理配置无效，请检查代理协议和地址".to_owned())
    }).transpose()
}

/// 验证本地回环 HTTPS 代理降级与非回环域名防绕过。
#[test]
fn local_proxy_downgrade_rejects_spoofed_hosts() {
    assert_eq!(normalize_proxy("HTTPS://127.0.0.1:7890/"), "http://127.0.0.1:7890");
    assert_eq!(normalize_proxy("https://localhost:7890"), "http://localhost:7890");
    assert_eq!(normalize_proxy("https://user:pass@127.0.0.1:7890"), "http://user:pass@127.0.0.1:7890");
    assert_eq!(normalize_proxy("https://localhost.evil.com:443"), "https://localhost.evil.com:443");
    assert_eq!(normalize_proxy("https://127.0.0.1.nip.io:8443"), "https://127.0.0.1.nip.io:8443");
    assert_eq!(normalize_proxy("https://evil.com/@127.0.0.1"), "https://evil.com/@127.0.0.1");
}

/// 验证假地址只开放给指定 HTTPS 域名。
#[test]
fn fake_ip_is_scoped() {
    let host = trusted_host("https://translate.volcengine.com/crx/translate/v1/").unwrap();
    for ip in ["198.18.0.1", "198.19.255.254", "fc00::1", "fc00:3fff::1"] {
        assert!(allowed(&host, ip.parse().unwrap()));
        assert!(!allowed("untrusted.org", ip.parse().unwrap()));
        assert!(trusted_host(&format!("https://{ip}/")).is_err());
    }
    for ip in ["127.0.0.1", "10.1.2.3", "172.16.1.2", "192.168.1.1", "169.254.1.1", "fd00::1", "fe80::1", "fc00:4000::1"] {
        assert!(!allowed(&host, ip.parse().unwrap()));
    }
    for url in ["https://api.github.com.evil.com", "https://api.github.com:444",
        "http://api.github.com", "https://[api.github.com]/", "https://evil.com@api.github.com/"] {
        assert!(trusted_host(url).is_err());
    }
}

/// 验证混合解析过滤与 DoH 兜底逻辑。
#[test]
fn resolve_filters_mixed_records_and_falls_back_to_doh() {
    let pub_ip = SocketAddr::from(([20, 205, 243, 168], 443));
    let fake_v4 = SocketAddr::from(([198, 18, 0, 5], 443));
    let bad_v6: SocketAddr = "[fd00::1]:443".parse().unwrap();
    let loop_ip = SocketAddr::from(([127, 0, 0, 1], 443));
    let mixed = resolve_with("api.github.com", "api.github.com:443", |_| Ok(vec![bad_v6, fake_v4, pub_ip]), |_| panic!()).unwrap();
    assert_eq!(mixed, vec![pub_ip, fake_v4]);
    let tun_only = resolve_with("api.github.com", "api.github.com:443", |_| Ok(vec![bad_v6, fake_v4]), |_| panic!()).unwrap();
    assert_eq!(tun_only, vec![fake_v4]);
    let doh_after_poison = resolve_with("github.com", "github.com:443", |_| Ok(vec![loop_ip]), |_| vec![pub_ip]).unwrap();
    assert_eq!(doh_after_poison, vec![pub_ip]);
    let doh_after_err = resolve_with("github.com", "github.com:443", |_| Err(io::Error::new(ErrorKind::NotFound, "nx")), |_| vec![pub_ip]).unwrap();
    assert_eq!(doh_after_err, vec![pub_ip]);
    let err = resolve_with("github.com", "github.com:443", |_| Ok(vec![loop_ip]), |_| vec![loop_ip]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);
}

/// 验证环境优先级、系统配置和通配符绕过。
#[test]
fn proxy_rules() {
    let host = "api.github.com";
    assert_eq!(server("http=x:8080;https=127.0.0.1:7890").unwrap(), "127.0.0.1:7890");
    assert_eq!(server("socks=localhost:1080").unwrap(), "socks5://localhost:1080");
    assert_eq!(normalize_proxy("HTTPS://127.0.0.1:7890/"), "http://127.0.0.1:7890");
    assert_eq!(normalize_proxy("SOCKS5H://127.0.0.1:1080"), "socks5://127.0.0.1:1080");
    let sys = || Some(("127.0.0.1:7890".into(), "<local>;*.GitHub.com;foo".into()));
    assert!(proxy_for(host, |_| None, sys).unwrap().is_none());
    assert!(proxy_for("dict.cnki.net", |_| None, sys).unwrap().is_some());
    assert!(!bypass("notgithub.com", "github.com", true));
    assert!(bypass(host, ".github.com:443", true));
    assert!(!bypass(host, "*.github.com:80", false));
    for var in ["HTTPS_PROXY", "http_proxy", "ALL_PROXY"] {
        let read = |k: &str| (k == var).then(|| "https://127.0.0.1:7890".into());
        assert!(proxy_for(host, read, sys).unwrap().is_some());
    }
    let read = |k: &str| (k == "NO_PROXY").then(|| "example.com,github.com".into());
    assert!(proxy_for(host, read, || panic!()).unwrap().is_none());
}
