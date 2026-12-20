//! URL 解析、安全协议校验、公网 IP 判定与重定向目标归一化，防范 SSRF。

use crate::error::NetError;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// URL 安全校验策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlPolicy {
    /// 仅放行无凭据的公网 HTTPS 地址（用于不可信 OA 下载与外部检索）。
    PublicHttpsOnly,
    /// 允许 HTTPS，并豁免本机 `localhost`/`127.0.0.1`/`::1` 的 HTTP（用于本地模型服务）。
    HttpsOrLocalhost,
}

/// 解析后的最小 HTTP/HTTPS URL 结构。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    /// 小写协议名（如 `https`、`http`）。
    pub scheme: String,
    /// 小写且已剥离方括号的主机名或 IP 文本。
    pub host: String,
    /// 显式端口（若有）。
    pub port: Option<u16>,
    /// 路径与查询串（以 `/` 开头）。
    pub path_and_query: String,
    /// 归一化后的完整 URL。
    pub raw: String,
}

impl ParsedUrl {
    /// 返回用于节流和 Host 头的 `host[:port]` 键。
    pub fn host_key(&self) -> String {
        match self.port {
            Some(p) => format!("{}:{p}", self.host),
            None => self.host.clone(),
        }
    }

    /// 返回不含查询与片段的路径部分（小写）。
    pub fn path_lower(&self) -> String {
        let path = self.path_and_query.split(['?', '#']).next().unwrap_or("/");
        path.trim_end_matches('/').to_ascii_lowercase()
    }
}

/// 判断主机名是否为本机回环名或地址（剥离方括号与 DNS 尾部根点）。
pub fn is_localhost_name(host: &str) -> bool {
    let lower = host
        .trim_matches(|c| c == '[' || c == ']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    lower == "localhost"
        || lower.ends_with(".localhost")
        || lower == "127.0.0.1"
        || lower == "::1"
}

/// 判断 IPv4 地址是否属于可公开路由的公网地址。
fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a != 0
        && a != 10
        && a != 127
        && !(a == 100 && (64..=127).contains(&b))
        && !(a == 169 && b == 254)
        && !(a == 172 && (16..=31).contains(&b))
        && !(a == 192 && b == 0 && (c == 0 || c == 2))
        && !(a == 192 && b == 168)
        && !(a == 198 && (b == 18 || b == 19))
        && !(a == 198 && b == 51 && c == 100)
        && !(a == 203 && b == 0 && c == 113)
        && a < 224
}

/// 判断 IPv6 地址是否属于可公开路由的公网地址（含 IPv4 映射检查）。
fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    let seg = ip.segments();
    if seg[..5].iter().all(|&n| n == 0) && (seg[5] == 0 || seg[5] == 0xffff) {
        let embedded = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_public_ipv4(embedded);
    }
    if ip.is_unspecified() || ip.is_loopback() {
        return false;
    }
    if (seg[0] & 0xfe00) == 0xfc00 || (seg[0] & 0xffc0) == 0xfe80 || (seg[0] & 0xffc0) == 0xfec0 {
        return false;
    }
    if (seg[0] & 0xff00) == 0xff00 || (seg[0] == 0x2001 && seg[1] == 0x0db8) {
        return false;
    }
    !(seg[0] == 0x2001 && (seg[1] & 0xffe0) == 0)
}

/// 判断任意 IP 地址是否为公网地址。
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

/// 拆分 authority 字段，拒绝 URL 凭据并解析主机与可选端口。
fn parse_authority(authority: &str, raw: &str) -> Result<(String, Option<u16>), NetError> {
    if authority.is_empty() {
        return Err(NetError::InvalidUrl(raw.to_string()));
    }
    if authority.contains('@') {
        return Err(NetError::CredentialsForbidden);
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']').ok_or_else(|| NetError::InvalidUrl(raw.to_string()))?;
        let host = rest[..end].to_ascii_lowercase();
        let after = &rest[end + 1..];
        let port = parse_optional_port(after, raw)?;
        return Ok((host, port));
    }
    if let Some((host_part, port_part)) = authority.rsplit_once(':') {
        let port = port_part.parse::<u16>().map_err(|_| NetError::InvalidUrl(raw.to_string()))?;
        return Ok((host_part.to_ascii_lowercase(), Some(port)));
    }
    Ok((authority.to_ascii_lowercase(), None))
}

/// 解析 IPv6 右括号后的可选端口片段。
fn parse_optional_port(after: &str, raw: &str) -> Result<Option<u16>, NetError> {
    if after.is_empty() {
        return Ok(None);
    }
    let digits = after.strip_prefix(':').ok_or_else(|| NetError::InvalidUrl(raw.to_string()))?;
    digits.parse::<u16>().map(Some).map_err(|_| NetError::InvalidUrl(raw.to_string()))
}

/// 解析原始 URL 文本为结构化对象。
pub fn parse_url(raw: &str) -> Result<ParsedUrl, NetError> {
    let trimmed = raw.trim();
    let (scheme_raw, rest) =
        trimmed.split_once("://").ok_or_else(|| NetError::InvalidUrl(trimmed.to_string()))?;
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
        return Err(NetError::InvalidUrl(trimmed.to_string()));
    }
    let split_at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(split_at);
    let (host, port) = parse_authority(authority, trimmed)?;
    if host.is_empty() || host.chars().any(char::is_whitespace) {
        return Err(NetError::InvalidUrl(trimmed.to_string()));
    }
    let path_and_query = if tail.is_empty() {
        "/".to_string()
    } else if tail.starts_with('/') {
        tail.to_string()
    } else {
        format!("/{tail}")
    };
    Ok(ParsedUrl { scheme, host, port, path_and_query, raw: trimmed.to_string() })
}

/// 提取 URL 前缀协议名（兼容 `file:///`、`javascript:`、`data:` 等非 HTTP 形态）。
fn extract_scheme(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let colon = trimmed.find(':')?;
    let scheme = &trimmed[..colon];
    if !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
        Some(scheme.to_ascii_lowercase())
    } else {
        None
    }
}

/// 按安全策略校验 URL：过滤危险协议、凭据、本机/私网地址。
pub fn validate_url(raw: &str, policy: UrlPolicy) -> Result<ParsedUrl, NetError> {
    if let Some(scheme) = extract_scheme(raw)
        && scheme != "http"
        && scheme != "https"
    {
        return Err(NetError::BlockedScheme(scheme));
    }
    let parsed = parse_url(raw)?;
    let local = is_localhost_name(&parsed.host);
    match (parsed.scheme.as_str(), policy) {
        ("https", _) => {}
        ("http", UrlPolicy::HttpsOrLocalhost) if local => {}
        ("http", _) => return Err(NetError::BlockedScheme("http".to_string())),
        (other, _) => return Err(NetError::BlockedScheme(other.to_string())),
    }
    if policy == UrlPolicy::PublicHttpsOnly && local {
        return Err(NetError::BlockedHost(parsed.host));
    }
    if let Ok(ip) = parsed.host.parse::<IpAddr>() {
        let allowed_local = policy == UrlPolicy::HttpsOrLocalhost && ip.is_loopback();
        if !allowed_local && !is_public_ip(ip) {
            return Err(NetError::BlockedIp(ip.to_string()));
        }
    }
    Ok(parsed)
}

/// 将重定向 Location（绝对或相对路径）解析为新的完整 URL。
pub fn resolve_redirect(base: &ParsedUrl, location: &str) -> Result<String, NetError> {
    let loc = location.trim();
    if loc.is_empty() {
        return Err(NetError::InvalidUrl("empty redirect location".to_string()));
    }
    if loc.contains("://") {
        return Ok(loc.to_string());
    }
    let host_fmt = if base.host.contains(':') { format!("[{}]", base.host) } else { base.host.clone() };
    let origin = match base.port {
        Some(p) => format!("{}://{host_fmt}:{p}", base.scheme),
        None => format!("{}://{host_fmt}", base.scheme),
    };
    if let Some(rest) = loc.strip_prefix("//") {
        return Ok(format!("{}://{rest}", base.scheme));
    }
    if loc.starts_with('/') {
        return Ok(format!("{origin}{loc}"));
    }
    let base_dir = base.path_and_query.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    Ok(format!("{origin}{base_dir}/{loc}"))
}
