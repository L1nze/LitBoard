//! 候选请求预算、URL 校验、逐跳凭据隔离和 PDF 校验。
use super::{AcquiredPdf, PdfAccess};
use crate::{ResearchError, discovery_cn::encode_query};
use litboard_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, NetError, ParsedUrl, UrlPolicy, resolve_redirect, validate_url};
use serde_json::Value;
use std::collections::HashSet;
use std::time::{Duration, Instant};

const TOTAL_SECONDS: u64 = 100;
const MAX_REQUESTS: usize = 32;
const MAX_PDF_BYTES: usize = 80 * 1024 * 1024;
const MAX_METADATA_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) enum RequestScope<'a> { Public, SemanticScholar, Elsevier, Pmc(&'a str) }

pub(super) struct Acquisition<'a> {
    client: &'a dyn HttpClient,
    pub access: &'a PdfAccess,
    cancel: &'a CancelToken,
    deadline: Instant,
    requests: usize,
    attempted: HashSet<String>,
    errors: Vec<String>,
    pmc_identity: Result<Option<String>, String>,
}

impl<'a> Acquisition<'a> {
    /// 初始化 PDF 获取预算与候选请求状态。
    pub fn new(client: &'a dyn HttpClient, access: &'a PdfAccess, cancel: &'a CancelToken, pmc_identity: Result<Option<String>, String>) -> Self {
        Self { client, access, cancel, deadline: Instant::now() + Duration::from_secs(TOTAL_SECONDS), requests: 0, attempted: HashSet::new(), errors: Vec::new(), pmc_identity }
    }

    /// 检查 PDF 获取的取消状态和请求预算。
    pub fn check(&self) -> Result<(), ResearchError> {
        self.cancel.check().map_err(|_| ResearchError::WebFetchBlocked("PDF 获取已取消".into()))?;
        if Instant::now() >= self.deadline || self.requests >= MAX_REQUESTS {
            return Err(ResearchError::WebFetchBlocked(format!("PDF 获取已达到时间或请求预算；{}", self.errors.join("；"))));
        }
        Ok(())
    }

    /// 汇总候选失败原因及人工获取指引。
    pub fn failure(self) -> ResearchError {
        let reason = if self.errors.is_empty() { "无可靠开放 PDF 链接".into() } else { self.errors.join("；") };
        ResearchError::WebFetchBlocked(format!("未取得 PDF：{reason}。登录、机构订阅或人工验证须由用户自行完成"))
    }

    /// 记录并去重各下载来源的失败原因。
    pub fn note(&mut self, source: &str, reason: &str) {
        let msg = format!("{source}：{reason}");
        if !self.errors.contains(&msg) { self.errors.push(msg); }
    }

    /// 按公开或 PMC 请求范围尝试下载 PDF。
    pub fn pdf(&mut self, source: &str, url: &str) -> Option<AcquiredPdf> {
        if super::pmc::is_pmc_address(url) {
            let Some(id) = super::pmc::pmcid_from_url(url) else { self.note(source, "无效 PMC 地址"); return None };
            return self.pdf_scoped(source, url, RequestScope::Pmc(&id));
        }
        self.pdf_scoped(source, url, RequestScope::Public)
    }

    /// 按授权范围下载并校验去重后的 PDF 候选。
    pub fn pdf_scoped(&mut self, source: &str, url: &str, auth: RequestScope<'_>) -> Option<AcquiredPdf> {
        let parsed = match self.scoped_url(url, auth) {
            Ok(parsed) => parsed,
            Err(err) => { self.note(source, &err); return None; }
        };
        if !self.attempted.insert(parsed.raw.clone()) { return None; }
        match self.request(&parsed.raw, "application/pdf", 20, auth) {
            Ok((response, _)) if valid_pdf(&response.body) => Some(AcquiredPdf { bytes: response.body, source: source.into() }),
            Ok(_) => { self.note(source, "返回内容不是有效 PDF 或超出体积上限"); None }
            Err(err) => { self.note(source, &err); None }
        }
    }

    /// 请求有体积限制的 JSON 元数据并记录错误。
    pub fn json(&mut self, source: &str, url: &str, auth: RequestScope<'_>) -> Option<Value> {
        match self.request(url, "application/json", 10, auth) {
            Ok((response, _)) if response.body.len() <= MAX_METADATA_BYTES => match serde_json::from_slice(&response.body) {
                Ok(value) => Some(value),
                Err(_) => { self.note(source, "元数据响应不是 JSON"); None }
            },
            Ok(_) => { self.note(source, "元数据响应过大"); None }
            Err(err) => { self.note(source, &err); None }
        }
    }

    /// 获取公开学术页面的 HTML 和落地地址。
    pub fn html(&mut self, source: &str, url: &str) -> Option<(String, ParsedUrl)> {
        self.html_scoped(source, url, RequestScope::Public)
    }

    /// 按请求范围获取有长度限制的落地页内容。
    pub fn html_scoped(&mut self, source: &str, url: &str, scope: RequestScope<'_>) -> Option<(String, ParsedUrl)> {
        match self.request(url, "text/html", 15, scope) {
            Ok((response, parsed)) => {
                let head = &response.body[..response.body.len().min(MAX_METADATA_BYTES)];
                Some((String::from_utf8_lossy(head).into_owned(), parsed))
            }
            Err(err) => { self.note(source, &err); None }
        }
    }

    /// 若宿主返回原始重定向，在此逐跳核验地址，仅对对应官方域发送认证头。
    fn request(&mut self, url: &str, accept: &str, seconds: u64, auth: RequestScope<'_>) -> Result<(HttpResponse, ParsedUrl), String> {
        let mut url = url.to_owned();
        for hop in 0..=5 {
            self.cancel.check().map_err(redacted_error)?;
            if self.requests >= MAX_REQUESTS || Instant::now() >= self.deadline { return Err("PDF 获取预算耗尽".into()); }
            let parsed = self.scoped_url(&url, auth)?;
            let req = self.build_request(&parsed, accept, seconds, auth);
            self.requests += 1;
            let response = self.client.send(&req, self.cancel).map_err(redacted_error)?;
            self.cancel.check().map_err(redacted_error)?;
            if Instant::now() >= self.deadline { return Err("总下载时间预算耗尽".into()); }
            if (300..400).contains(&response.status) {
                if hop == 5 { return Err("重定向次数超限".into()); }
                let loc = response.header("location").ok_or("重定向缺少目标")?;
                url = resolve_location(&parsed, loc)?;
                continue;
            }
            if !response.is_success() { return Err(format!("HTTP {}", response.status)); }
            return Ok((response, parsed));
        }
        Err("重定向次数超限".into())
    }

    /// 构造限时请求并仅向官方域附加认证头。
    fn build_request(&self, parsed: &ParsedUrl, accept: &str, seconds: u64, auth: RequestScope<'_>) -> HttpRequest {
        let mut req = HttpRequest::get(&parsed.raw);
        req.headers.insert("Accept".into(), accept.into());
        req.headers.insert("User-Agent".into(), "LitBoard-Rust/2.0".into());
        match auth {
            RequestScope::SemanticScholar if official(parsed, "api.semanticscholar.org") && !self.access.s2_api_key.is_empty() => {
                req.headers.insert("x-api-key".into(), self.access.s2_api_key.clone());
            }
            RequestScope::Elsevier if official(parsed, "api.elsevier.com") && !self.access.elsevier_api_key.is_empty() => {
                req.headers.insert("X-ELS-APIKey".into(), self.access.elsevier_api_key.clone());
            }
            _ => {}
        }
        let remaining = self.deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
        req.timeout_ms = remaining.min(seconds * 1000).max(1);
        req
    }

    /// PMC 候选每跳仍限于官方域和同一篇 PMCID。
    fn scoped_url(&self, raw: &str, scope: RequestScope<'_>) -> Result<ParsedUrl, String> {
        let parsed = self.safe_url(raw)?;
        if let RequestScope::Pmc(id) = scope && !super::pmc::matches_article(&parsed, id) { return Err("PMC 链接越域或文献身份不一致".into()); }
        if super::pmc::is_pmc_address(&parsed.raw) {
            let known = self.pmc_identity.as_ref().map_err(|e| e.clone())?;
            let id = super::pmc::pmcid_from_url(&parsed.raw).ok_or("无效 PMC 地址")?;
            if known.as_ref().is_some_and(|known| known != &id) { return Err("PMC 链接与已登记 PMCID 不一致".into()); }
        }
        Ok(parsed)
    }

    /// 校验候选地址并拦截付费接口及凭据越域。
    fn safe_url(&self, raw: &str) -> Result<ParsedUrl, String> {
        if raw.len() > 8192 || raw.chars().any(|ch| ch.is_control() || ch == '\\') { return Err("无效 URL".into()); }
        let policy = if self.access.allow_loopback { UrlPolicy::HttpsOrLocalhost } else { UrlPolicy::PublicHttpsOnly };
        let parsed = validate_url(raw, policy).map_err(redacted_error)?;
        let parsed = validate_url(&normalized_url(&parsed), policy).map_err(redacted_error)?;
        if parsed.host.trim_end_matches('.') == "content.openalex.org"
            || (parsed.host.trim_end_matches('.') == "api.openalex.org" && parsed.path_lower().contains("/content")) {
            return Err("禁止默认使用付费 OpenAlex Content API".into());
        }
        self.check_credentials(&parsed)?;
        Ok(parsed)
    }

    /// 拒绝候选或显式跳转 URL 中出现在错误域名的宿主凭据。
    fn check_credentials(&self, parsed: &ParsedUrl) -> Result<(), String> {
        let pairs = [(&self.access.openalex_key, "api.openalex.org"), (&self.access.s2_api_key, "api.semanticscholar.org"), (&self.access.elsevier_api_key, "api.elsevier.com")];
        for (secret, host) in pairs {
            if has_secret(&parsed.raw, secret) && !official(parsed, host) { return Err("候选 URL 包含非授权域凭据".into()); }
        }
        if has_secret(&parsed.raw, &self.access.openalex_email) && !official(parsed, "api.openalex.org") && !official(parsed, "api.unpaywall.org") {
            return Err("候选 URL 包含非授权域邮箱".into());
        }
        Ok(())
    }
}

/// 相对跳转基于实际落地页，去掉旧查询串后交给公共 URL 解析。
pub(super) fn resolve_location(base: &ParsedUrl, location: &str) -> Result<String, String> {
    let loc = location.trim();
    if loc.chars().any(|ch| ch.is_control() || ch == '\\') { return Err("无效重定向地址".into()); }
    if let Some(scheme) = loc.split(['/', '?', '#']).next().and_then(|part| part.split_once(':').map(|(scheme, _)| scheme))
        && !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") { return Err("禁止非 HTTP 重定向".into()); }
    let mut base = base.clone();
    base.path_and_query = base.path_and_query.split(['?', '#']).next().unwrap_or("/").into();
    if loc.starts_with('?') { return Ok(format!("{}{}", normalized_url(&base), loc)); }
    resolve_redirect(&base, loc).map_err(redacted_error)
}

/// 去除路径中的点段，保留真实 URL 查询参数及其转义。
fn normalized_url(url: &ParsedUrl) -> String {
    let target = url.path_and_query.split('#').next().unwrap_or("/");
    let (path, query) = target.split_once('?').map_or((target, None), |(path, query)| (path, Some(query)));
    let mut parts = Vec::new();
    for part in path.split('/').skip(1) {
        let dots = part.to_ascii_lowercase().replace("%2e", ".");
        match dots.as_str() {
            "." => {},
            ".." => { parts.pop(); },
            _ => parts.push(part),
        }
    }
    let host = if url.host.contains(':') { format!("[{}]", url.host) } else { url.host.clone() };
    let port = url.port.map_or_else(String::new, |p| format!(":{p}"));
    let mut raw = format!("{}://{host}{port}/{}", url.scheme, parts.join("/"));
    if let Some(query) = query { raw.push('?'); raw.push_str(query); }
    raw
}

/// 确认地址使用指定官方 HTTPS 域和端口。
fn official(parsed: &ParsedUrl, host: &str) -> bool {
    parsed.scheme == "https" && parsed.host == host && parsed.port.is_none_or(|port| port == 443)
}

/// 检测地址是否含原始或编码后的凭据。
fn has_secret(url: &str, secret: &str) -> bool {
    if secret.is_empty() { return false; }
    let encoded = encode_query(secret);
    if secret.len() >= 8 { return url.contains(secret) || url.contains(&encoded); }
    url.split(['?', '&', '=', '/', '#']).any(|part| part == secret || part == encoded)
}

/// 检查 PDF 文件头、结束标记和大小。
fn valid_pdf(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"%PDF-") || bytes.len() > MAX_PDF_BYTES { return false; }
    let tail = &bytes[bytes.len().saturating_sub(64 * 1024)..];
    tail.windows(5).any(|part| part == b"%%EOF")
}

/// 不向模型返回可能包含 URL、密钥或上游响应正文的原始网络错误。
fn redacted_error(err: NetError) -> String {
    match err {
        NetError::HttpStatus { status, .. } => format!("HTTP {status}"),
        NetError::Timeout(_) => "请求超时".into(),
        NetError::Cancelled => "已取消".into(),
        NetError::QuotaBlocked { .. } => "上游限流".into(),
        NetError::BodyTooLarge { .. } => "响应过大".into(),
        NetError::TooManyRedirects(_) => "重定向次数超限".into(),
        NetError::InvalidUrl(_) | NetError::BlockedScheme(_) | NetError::CredentialsForbidden | NetError::BlockedHost(_) | NetError::BlockedIp(_) | NetError::HostNotAllowed(_) => "URL 安全校验失败".into(),
        _ => "网络请求失败".into(),
    }
}
