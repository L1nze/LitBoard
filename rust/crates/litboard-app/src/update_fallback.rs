//! GitHub API 403/429 限流或异常时的网页发布页兜底解析（`releases/latest` 302 与 `expanded_assets`）。
#![forbid(unsafe_code)]

use super::update_download::ReleaseAsset;
use super::{compare_semver, normalize_tag};
use litboard_platform::UpdateStatus;
use std::cmp::Ordering;
use std::io::Read;

const RELEASE_ROOT: &str = "https://github.com/L1nze/LitBoard/releases";
const LATEST_PAGE_URL: &str = "https://github.com/L1nze/LitBoard/releases/latest";
const TAG_PREFIX: &str = "https://github.com/L1nze/LitBoard/releases/tag/";
const REL_TAG_PREFIX: &str = "/L1nze/LitBoard/releases/tag/";
const RETRY_BACKOFF: std::time::Duration = std::time::Duration::from_millis(400);

enum CallErr {
    Status(String),
    Transport(String),
}

/// 将底层请求错误归类为状态码错误或可重试传输错误。
fn classify_err(err: ureq::Error) -> CallErr {
    match err {
        ureq::Error::Status(_, _) => CallErr::Status(format_ureq_err(err)),
        ureq::Error::Transport(_) => CallErr::Transport(format_ureq_err(err)),
    }
}

/// 执行受限内置 GET 请求，代理故障时回退直连，直连抖动时轻度重试。
pub(super) fn call_builtin(url: &str, accept: Option<&str>, seconds: u64) -> Result<ureq::Response, String> {
    let via_proxy = litboard_net::builtin_uses_proxy(url);
    let primary_req = litboard_net::builtin_request("GET", url, seconds)?;
    let send = |req: ureq::Request| {
        let req = match accept { Some(v) => req.set("Accept", v), None => req };
        req.call().map_err(classify_err)
    };
    let direct = || {
        let req = litboard_net::builtin_request_direct("GET", url, seconds)?;
        match send(req) {
            Ok(resp) => Ok(resp),
            Err(CallErr::Status(msg) | CallErr::Transport(msg)) => Err(msg),
        }
    };
    call_with_fallback(via_proxy, move || send(primary_req), direct, || std::thread::sleep(RETRY_BACKOFF))
}

/// 编排代理回退直连与直连单次重试，避免重复报错掩盖根因。
fn call_with_fallback<T>(
    via_proxy: bool,
    primary: impl FnOnce() -> Result<T, CallErr>,
    direct: impl FnOnce() -> Result<T, String>,
    wait: impl FnOnce(),
) -> Result<T, String> {
    let first = match primary() {
        Ok(ok) => return Ok(ok),
        Err(CallErr::Status(msg)) => return Err(msg),
        Err(CallErr::Transport(msg)) => msg,
    };
    if via_proxy {
        return direct().map_err(|second| format!("代理不可用（{first}），直连也失败（{second}）"));
    }
    wait();
    direct()
}

/// 通过 GitHub 网页发布页（不受 60 次/小时 API 限流）兜底检查最新版本与附件。
pub(super) fn fetch_via_web_fallback(current: &str, portable: bool) -> Result<(UpdateStatus, Option<ReleaseAsset>, String), String> {
    let tag = fetch_latest_web_tag()?;
    let release_url = format!("{TAG_PREFIX}{tag}");
    if compare_semver(&tag, current) != Ordering::Greater {
        return Ok((UpdateStatus::UpToDate { current_version: normalize_tag(current) }, None, String::new()));
    }
    let asset = fetch_expanded_asset(&tag, portable).ok().flatten();
    let status = UpdateStatus::Available { version: normalize_tag(&tag), release_url };
    Ok((status, asset, String::new()))
}

/// 请求 `releases/latest` 并从 302 Location 或 HTML `og:url` 提取正式 3 段版本标签。
fn fetch_latest_web_tag() -> Result<String, String> {
    let resp = call_builtin(LATEST_PAGE_URL, Some("text/html"), 12)?;
    if matches!(resp.status(), 301 | 302 | 303 | 307 | 308) {
        let loc = resp.header("Location").ok_or("发布页跳转缺少 Location")?;
        return parse_tag_from_location(loc).ok_or_else(|| "未识别到正式版本标签".into());
    }
    if resp.status() != 200 { return Err(format!("备用发布页返回 HTTP {}", resp.status())); }
    let html = read_limited(resp, 524_288)?;
    parse_tag_from_html(&html).ok_or_else(|| "备用发布页未包含正式版本标签".into())
}

/// 请求 `expanded_assets/<tag>` 页面并提取官方安装包与可选 SHA-256 摘要。
fn fetch_expanded_asset(tag: &str, portable: bool) -> Result<Option<ReleaseAsset>, String> {
    let url = format!("{RELEASE_ROOT}/expanded_assets/{tag}");
    let resp = call_builtin(&url, Some("text/html"), 12)?;
    if resp.status() != 200 { return Ok(None); }
    let html = read_limited(resp, 1_048_576)?;
    Ok(parse_for(&html, tag, Some(portable)))
}

/// 读取有限长度的 HTTP 文本响应，防止超大响应占满内存。
fn read_limited(resp: ureq::Response, max_bytes: u64) -> Result<String, String> {
    let mut text = String::new();
    resp.into_reader().take(max_bytes + 1).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if text.len() as u64 > max_bytes { return Err("发布页响应过大".into()); }
    Ok(text)
}

/// 将 `ureq::Error` 规整为带诊断建议的中文错误说明。
pub(super) fn format_ureq_err(err: ureq::Error) -> String {
    match err {
        ureq::Error::Status(403, _) => "GitHub API 访问受限或触发匿名限流 (HTTP 403)".into(),
        ureq::Error::Status(429, _) => "GitHub API 请求过于频繁 (HTTP 429)".into(),
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        ureq::Error::Transport(t) => format_transport_err(t.kind(), &t.to_string()),
    }
}

/// 按底层传输故障类别输出明确中文诊断。
fn format_transport_err(kind: ureq::ErrorKind, detail: &str) -> String {
    let lower = detail.to_ascii_lowercase();
    match kind {
        ureq::ErrorKind::InvalidProxyUrl => "代理地址格式无效，请检查系统或环境变量代理设置".into(),
        ureq::ErrorKind::ProxyConnect => "代理服务器连接失败，请确认系统代理已启动".into(),
        ureq::ErrorKind::ProxyUnauthorized => "代理服务器需要身份验证".into(),
        ureq::ErrorKind::Dns if detail.contains("非公网") => "域名解析异常（可能被污染或处于未支持的代理网段）".into(),
        ureq::ErrorKind::Dns => "域名解析失败（本地与加密 DNS 均不可达）".into(),
        ureq::ErrorKind::ConnectionFailed | ureq::ErrorKind::Io
            if ["cert", "certificate", "issuer", "expired", "webpki", "not valid"].iter().any(|k| lower.contains(k)) =>
        {
            "安全证书校验失败，请检查系统时间或代理证书".into()
        }
        ureq::ErrorKind::ConnectionFailed | ureq::ErrorKind::Io => "无法连接 GitHub（连接超时或网络阻断）".into(),
        other => format!("网络连接失败（{other}）"),
    }
}

/// 从官方 302 跳转地址提取严格 3 段语义版本标签（拒绝预发布和外部域）。
pub(super) fn parse_tag_from_location(location: &str) -> Option<String> {
    let clean = location.trim().split(['?', '#']).next()?;
    let tag = clean.strip_prefix(TAG_PREFIX).or_else(|| clean.strip_prefix(REL_TAG_PREFIX))?;
    is_stable_tag(tag).then(|| tag.to_owned())
}

/// 从 HTML 头部 `og:url` 元标签提取正式版本标签。
pub(super) fn parse_tag_from_html(html: &str) -> Option<String> {
    let head = html.split("</head>").next().unwrap_or(html);
    for needle in ["property=\"og:url\" content=\"", "property='og:url' content='"] {
        if let Some(rest) = head.split_once(needle).map(|(_, r)| r)
            && let Some(url) = rest.split(['"', '\'']).next()
            && let Some(tag) = parse_tag_from_location(url)
        {
            return Some(tag);
        }
    }
    None
}

/// 校验标签是否为 `v?X.Y.Z` 正式三段版本（与 `identity::stable_version` 保持一致）。
fn is_stable_tag(tag: &str) -> bool {
    super::identity::stable_version(tag).is_some()
}

/// 从 GitHub `expanded_assets` HTML 中解析官方安装包下载链接与摘要。
#[cfg(test)]
pub(super) fn parse_asset_from_expanded_html(html: &str, tag: &str) -> Option<ReleaseAsset> {
    parse_for(html, tag, None)
}

/// 将摘要限制在同一附件行内。
pub(super) fn parse_for(html: &str, tag: &str, portable: Option<bool>) -> Option<ReleaseAsset> {
    let ver = super::identity::stable_version(tag)?;
    let root = format!("{RELEASE_ROOT}/download/{tag}");
    let rel_root = format!("/L1nze/LitBoard/releases/download/{tag}");
    for name in super::identity::candidates(ver, portable) {
        let rel = format!("{rel_root}/{name}");
        let abs = format!("{root}/{name}");
        let row = html.split("</li>").find(|row| [rel.as_str(), abs.as_str()].iter().any(|url| {
            row.contains(&format!("href=\"{url}\"")) || row.contains(&format!("href='{url}'"))
        }));
        if let Some(row) = row {
            let digest = extract_sha256_digest(row);
            return Some(ReleaseAsset {
                name, url: abs, digest, sums_url: format!("{root}/SHA256SUMS.txt"),
            });
        }
    }
    None
}

/// 在附近 HTML 片段中提取 `sha256:<64-hex>` 摘要。
fn extract_sha256_digest(snippet: &str) -> Option<String> {
    let rest = snippet.split_once("sha256:")?.1;
    let hex: String = rest.chars().take(64).collect();
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
        && !rest.as_bytes().get(64).is_some_and(u8::is_ascii_hexdigit) {
        Some(format!("sha256:{}", hex.to_ascii_lowercase()))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 校验跳转标签、HTML 头部回退与扩展附件摘要解析。
    #[test]
    fn parses_official_web_fallback_and_rejects_untrusted() {
        assert_eq!(parse_tag_from_location("https://github.com/L1nze/LitBoard/releases/tag/v2.1.0"), Some("v2.1.0".into()));
        assert_eq!(parse_tag_from_location("/L1nze/LitBoard/releases/tag/v2.1.0?ref=1"), Some("v2.1.0".into()));
        assert_eq!(parse_tag_from_location("https://github.com/L1nze/LitBoard/releases/tag/v2.1.0-beta.1"), None);
        assert_eq!(parse_tag_from_location("https://evil.example/L1nze/LitBoard/releases/tag/v2.1.0"), None);
        let html = r#"<html><head><meta property="og:url" content="https://github.com/L1nze/LitBoard/releases/tag/v2.2.0"></head></html>"#;
        assert_eq!(parse_tag_from_html(html), Some("v2.2.0".into()));
        let digest = format!("sha256:{}", "a".repeat(64));
        let assets = format!(r#"<li><a href="/L1nze/LitBoard/releases/download/v2.1.0/LitBoard-Setup-2.1.0-x64.exe">exe</a><span>{digest}</span></li>"#);
        let parsed = parse_asset_from_expanded_html(&assets, "v2.1.0").expect("asset");
        assert_eq!(parsed.name, "LitBoard-Setup-2.1.0-x64.exe");
        assert_eq!(parsed.digest.as_deref(), Some(digest.as_str()));
        assert!(parsed.sums_url.ends_with("/v2.1.0/SHA256SUMS.txt"));
    }

    /// 校验代理回退直连、直连重试与中文传输诊断。
    #[test]
    fn fallback_handles_proxy_recovery_direct_retry_and_diagnostics() {
        let proxy_fail = || Err(CallErr::Transport("代理服务器连接失败".into()));
        assert_eq!(call_with_fallback(true, proxy_fail, || Ok("direct-ok"), || panic!()).unwrap(), "direct-ok");
        let both = call_with_fallback(true, proxy_fail, || Err::<&str, _>("域名解析失败".into()), || panic!()).unwrap_err();
        assert!(both.contains("代理不可用") && both.contains("直连也失败"));
        let status_err = call_with_fallback(true, || Err::<&str, _>(CallErr::Status("HTTP 403".into())), || panic!(), || panic!()).unwrap_err();
        assert_eq!(status_err, "HTTP 403");
        let retried = std::cell::Cell::new(false);
        let direct_fail = || Err(CallErr::Transport("域名解析失败".into()));
        assert_eq!(call_with_fallback(false, direct_fail, || Ok("retry-ok"), || retried.set(true)).unwrap(), "retry-ok");
        assert!(retried.get());
        assert!(format_transport_err(ureq::ErrorKind::Dns, "DNS 返回非公网地址").contains("污染"));
        assert!(format_transport_err(ureq::ErrorKind::Dns, "nxdomain").contains("加密 DNS"));
        assert!(format_transport_err(ureq::ErrorKind::ProxyConnect, "").contains("代理服务器"));
        assert!(format_transport_err(ureq::ErrorKind::Io, "tls certificate invalid").contains("安全证书"));
        assert!(format_transport_err(ureq::ErrorKind::ConnectionFailed, "").contains("无法连接 GitHub"));
    }
}
