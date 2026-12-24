//! 固定 Elsevier 官方端点的单跳请求、有限重试与摘要解析。

use litboard_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, NetError, parse_retry_after_secs};
use crate::normalize::{normalize_doi, strip_jats_html};
use serde_json::Value;
use std::time::{Duration, Instant};

const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_ABSTRACT: usize = 100_000;

/// 已经核验 DOI 的出版商题录与摘要。
pub struct AbstractRecord {
    /// 出版商题名。
    pub title: String,
    /// 出版源名称。
    pub publication_name: String,
    /// Scopus 标识。
    pub scopus_id: String,
    /// 清洗后的摘要文本。
    pub abstract_text: String,
}

/// 向固定官方域执行单跳 DOI 请求，验证响应身份并清洗凭据。
pub fn fetch(http: &dyn HttpClient, key: &str, doi: &str, cancel: &CancelToken, batch_end: Instant) -> Result<AbstractRecord, &'static str> {
    if key.trim().is_empty() { return Err("missing_key"); }
    if normalize_doi(doi) != doi || doi.is_empty() || doi.len() > 512 || doi.chars().any(char::is_control) || doi.contains(key) { return Err("invalid_doi"); }
    let deadline = batch_end.min(Instant::now() + Duration::from_secs(60));
    let url = format!("https://api.elsevier.com/content/abstract/doi/{}?view=META_ABS", encode_segment(doi));
    let mut request = HttpRequest::get(url);
    request.headers.insert("Accept".into(), "application/json".into());
    request.headers.insert("X-ELS-APIKey".into(), key.into());
    for attempt in 0..4 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if cancel.is_cancelled() { return Err("cancelled"); }
        if remaining.is_zero() { return Err("timeout"); }
        request.timeout_ms = remaining.as_millis().clamp(1, 30_000) as u64;
        match request_once(http, &request, cancel) {
            Ok(response) => return parse_response(response, doi, key),
            Err(failure) => {
                if !failure.retryable || attempt == 3 { return Err(failure.status); }
                let wait = failure.retry_after.unwrap_or(1 << attempt);
                if let Err(reason) = wait_retry(wait, deadline, cancel) {
                    return Err(if reason == "retry_later" && failure.status == "rate_limited" { failure.status } else { reason });
                }
            }
        }
    }
    Err("request_failed")
}

struct Failure { status: &'static str, retryable: bool, retry_after: Option<u64> }

/// 单跳请求出版商摘要并归类失败状态。
fn request_once(http: &dyn HttpClient, request: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, Failure> {
    match http.send_once(request, cancel) {
        Ok(response) if response.is_success() => Ok(response),
        Ok(response) => Err(http_failure(response.status, parse_retry_after_secs(&response.headers))),
        Err(NetError::HttpStatus { status, retry_after_secs, .. }) => Err(http_failure(status, retry_after_secs)),
        Err(NetError::QuotaBlocked { .. }) => Err(failed("rate_limited")),
        Err(NetError::Cancelled) => Err(failed("cancelled")),
        Err(NetError::Timeout(_)) => Err(failed("timeout")),
        Err(NetError::BodyTooLarge { .. }) => Err(failed("response_too_large")),
        Err(NetError::TooManyRedirects(_)) => Err(failed("redirect_refused")),
        Err(_) => Err(failed("transport_failed")),
    }
}

/// 构造不可重试的摘要请求失败状态。
fn failed(status: &'static str) -> Failure {
    Failure { status, retryable: false, retry_after: None }
}

/// 按 HTTP 状态判定摘要错误类型和重试资格。
fn http_failure(code: u16, retry_after: Option<u64>) -> Failure {
    let status = match code {
        300..=399 => "redirect_refused",
        401 => "unauthorized",
        403 => "not_entitled",
        404 => "not_found",
        429 => "rate_limited",
        500 | 502 | 503 | 504 => "service_unavailable",
        _ => "http_error",
    };
    Failure { status, retryable: matches!(code, 429 | 500 | 502 | 503 | 504), retry_after }
}

/// 在摘要获取时限内可取消地等待重试。
fn wait_retry(seconds: u64, deadline: Instant, cancel: &CancelToken) -> Result<(), &'static str> {
    if seconds > 30 { return Err("retry_later"); }
    let until = Instant::now() + Duration::from_secs(seconds);
    if until >= deadline { return Err("retry_later"); }
    while Instant::now() < until {
        if cancel.is_cancelled() { return Err("cancelled"); }
        std::thread::sleep(until.saturating_duration_since(Instant::now()).min(Duration::from_millis(50)));
    }
    Ok(())
}

/// 将字符串按 URL 路径段规则进行百分号编码。
pub(super) fn encode_segment(input: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(b));
        } else {
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    encoded
}

/// 核验出版商 DOI 后解析并脱敏摘要及题录。
fn parse_response(response: HttpResponse, doi: &str, key: &str) -> Result<AbstractRecord, &'static str> {
    if response.body.len() > MAX_RESPONSE { return Err("response_too_large"); }
    let data: Value = serde_json::from_slice(&response.body).map_err(|_| "invalid_response")?;
    let root = data.get("abstracts-retrieval-response").unwrap_or(&data);
    let core = root.get("coredata").ok_or("invalid_response")?;
    if !core.is_object() { return Err("invalid_response"); }
    let returned_doi = ["prism:doi", "doi"].iter().find_map(|name| core.get(*name).map(textify)).unwrap_or_default();
    if normalize_doi(&returned_doi) != doi { return Err("doi_mismatch"); }
    let mut abstract_text = find_text(core, &["dc:description", "description", "abstract", "abstracts"]);
    if abstract_text.is_empty() {
        abstract_text = find_text(root, &["dc:description", "description", "abstract", "abstracts"]);
    }
    if abstract_text.len() > MAX_ABSTRACT { return Err("abstract_too_large"); }
    Ok(AbstractRecord {
        title: redact(find_text(core, &["dc:title", "title"]), key),
        publication_name: redact(find_text(core, &["prism:publicationName"]), key),
        scopus_id: redact(find_text(core, &["dc:identifier", "eid"]), key),
        abstract_text: redact(abstract_text, key),
    })
}

/// 移除返回文本中原样出现的密钥。
pub fn redact(text: String, key: &str) -> String {
    if key.is_empty() { text } else { text.replace(key, "[redacted]") }
}

/// 递归查找候选字段中的首个非空文本。
fn find_text(value: &Value, names: &[&str]) -> String {
    if let Some(object) = value.as_object() {
        for name in names {
            if let Some(child) = object.get(*name) {
                let text = textify(child);
                if !text.is_empty() { return text; }
            }
        }
        return first_text(object.values(), names);
    }
    value.as_array().map_or_else(String::new, |children| first_text(children.iter(), names))
}

/// 在子节点依次递归寻找指定字段文本。
fn first_text<'a>(children: impl Iterator<Item = &'a Value>, names: &[&str]) -> String {
    children.map(|child| find_text(child, names)).find(|text| !text.is_empty()).unwrap_or_default()
}

/// 将出版商嵌套字段转换为去标签的正文文本。
fn textify(value: &Value) -> String {
    match value {
        Value::String(text) => strip_jats_html(text),
        Value::Number(number) => number.to_string(),
        Value::Array(children) => join_text(children.iter()),
        Value::Object(object) => {
            for name in ["$", "_", "text", "ce:para", "para"] {
                if let Some(child) = object.get(name) {
                    let text = textify(child);
                    if !text.is_empty() { return text; }
                }
            }
            join_text(object.iter().filter(|(name, _)| !name.starts_with('@')).map(|(_, child)| child))
        }
        _ => String::new(),
    }
}

/// 拼接各子节点转换后的非空文本。
fn join_text<'a>(children: impl Iterator<Item = &'a Value>) -> String {
    children.map(textify).filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" ")
}
