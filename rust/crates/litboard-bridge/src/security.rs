//! 桥接服务安全校验：常量时间令牌比对、Host 防 DNS Rebinding 与扩展 Origin 策略。

use std::collections::BTreeMap;

/// 安全拒绝详情（映射为 401 或 403 响应）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityRejection {
    /// HTTP 状态码（401 或 403）。
    pub status: u16,
    /// 可读拒绝原因。
    pub message: String,
}

/// 常量时间字节比较：避免因提前短路泄露令牌字节信息。
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let max_len = left.len().max(right.len());
    let mut diff = left.len() ^ right.len();
    for i in 0..max_len {
        let a = *left.get(i).unwrap_or(&0);
        let b = *right.get(i).unwrap_or(&0);
        diff |= usize::from(a ^ b);
    }
    diff == 0
}

/// 从 `X-LitBoard-Token` 或 `Authorization: Bearer <token>` 中提取并常量时间校验令牌。
pub fn verify_token(
    headers: &BTreeMap<String, String>,
    expected_token: &str,
) -> Result<(), SecurityRejection> {
    if expected_token.is_empty() {
        return Err(SecurityRejection { status: 401, message: "服务端未配置访问令牌".into() });
    }
    let supplied = extract_supplied_token(headers);
    match supplied {
        Some(tok) if constant_time_eq(tok.as_bytes(), expected_token.as_bytes()) => Ok(()),
        _ => Err(SecurityRejection { status: 401, message: "令牌无效或缺失".into() }),
    }
}

/// 读取请求头中的令牌值（兼容 `X-LitBoard-Token` 与 `Authorization: Bearer`）。
fn extract_supplied_token(headers: &BTreeMap<String, String>) -> Option<&str> {
    if let Some(tok) = header_ci(headers, "x-litboard-token") {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    if let Some(auth) = header_ci(headers, "authorization")
        && let Some((scheme, value)) = auth.trim().split_once(' ')
        && scheme.eq_ignore_ascii_case("bearer")
    {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

/// 校验 `Host` 请求头仅指向本机回环地址与实际端口，防御 DNS Rebinding 攻击。
pub fn validate_host_header(
    host: Option<&str>,
    bound_port: u16,
) -> Result<(), SecurityRejection> {
    let Some(raw) = host.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(SecurityRejection { status: 403, message: "缺少 Host 请求头".into() });
    };
    let port_str = bound_port.to_string();
    let allowed = [
        "127.0.0.1".to_owned(),
        format!("127.0.0.1:{port_str}"),
        "[::1]".to_owned(),
        format!("[::1]:{port_str}"),
    ];
    if allowed.iter().any(|candidate| raw.eq_ignore_ascii_case(candidate)) {
        return Ok(());
    }
    Err(SecurityRejection { status: 403, message: format!("非法 Host 来源：{raw}") })
}

/// 校验 `Origin` 请求头：无 Origin 放行；仅允许扩展来源并反射 CORS；拒绝任意网页 Origin。
pub fn validate_origin_header(origin: Option<&str>) -> Result<Option<String>, SecurityRejection> {
    let Some(raw) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if is_allowed_extension_origin(raw) {
        return Ok(Some(raw.to_owned()));
    }
    Err(SecurityRejection { status: 403, message: format!("拒绝跨站 Origin：{raw}") })
}

/// 判断 Origin 是否为合法的 Chrome / Firefox / Edge 扩展来源。
fn is_allowed_extension_origin(origin: &str) -> bool {
    let id = origin
        .strip_prefix("chrome-extension://")
        .or_else(|| origin.strip_prefix("moz-extension://"))
        .or_else(|| origin.strip_prefix("extension://"));
    let Some(id) = id else {
        return false;
    };
    (8..=64).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// 忽略大小写查询请求头。
pub(crate) fn header_ci<'a>(headers: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}
