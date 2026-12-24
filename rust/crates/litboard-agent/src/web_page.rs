//! 学术网页逐跳验证、正文提取和有界续读缓存。
use crate::AgentError;
use litboard_net::{CancelToken, HostWhitelist, HttpClient, HttpRequest, HttpResponse, parse_url, resolve_redirect};
use litboard_research::webfetch::{check_academic_url, detect_truncation, parse_web_fetch_response};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MAX_BYTES: usize = 2 * 1024 * 1024;
const WINDOW: usize = 4000;
const MAX_HOPS: usize = 5;

struct Page {
    title: String,
    source: String,
    body: String,
    partial: bool,
}

type CacheEntry = (String, String, Instant, Arc<Page>);

#[derive(Default)]
pub(crate) struct Cache(Mutex<VecDeque<CacheEntry>>);

impl Cache {
    /// 只复用同一会话最近成功取得的正文。
    fn lookup(&self, session: &str, url: &str) -> Option<Arc<Page>> {
        let mut entries = self.0.lock().ok()?;
        entries.retain(|entry| entry.2.elapsed().as_secs() < 600);
        entries.iter().find(|entry| entry.0 == session && entry.1 == url).map(|entry| entry.3.clone())
    }

    /// 每个工具实例最多保留八篇成功页面。
    fn insert(&self, session: &str, url: &str, page: Arc<Page>) {
        if let Ok(mut entries) = self.0.lock() {
            entries.retain(|entry| entry.0 != session || entry.1 != url);
            entries.push_front((session.into(), url.into(), Instant::now(), page));
            entries.truncate(8);
        }
    }
}

/// 约束网址格式、学术域和 HTTPS 标准端口。
fn academic(raw: &str) -> Result<String, AgentError> {
    let url = check_academic_url(raw, &HostWhitelist::academic_defaults())
        .map_err(|err| AgentError::InvalidInput(err.to_string()))?;
    if url.len() > 2048 || url.contains('\\') || url.chars().any(char::is_whitespace)
        || url.chars().any(char::is_control) || parse_url(&url)?.port.is_some_and(|port| port != 443) {
        return Err(AgentError::InvalidInput("无效学术网页地址".into()));
    }
    Ok(url)
}

/// 逐跳校验地址，拒绝非学术落点和错误状态。
fn download(http: &dyn HttpClient, url: &str, cancel: &CancelToken) -> Result<Page, AgentError> {
    let mut current = url.to_owned();
    for _ in 0..=MAX_HOPS {
        cancel.check()?;
        let mut request = HttpRequest::get(&current);
        request.headers.insert("User-Agent".into(), "LitBoard-Rust/0.2".into());
        let response = http.send_once(&request, cancel)?;
        cancel.check()?;
        if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
            let location = response.header("location").ok_or_else(|| upstream("跳转缺少目标地址"))?;
            current = academic(&resolve_redirect(&parse_url(&current)?, location)?)?;
            continue;
        }
        if response.status != 200 { return Err(upstream(&format!("页面返回 HTTP {}", response.status))); }
        return parse_page(&response, &current);
    }
    Err(upstream("网页跳转次数超限"))
}

/// 拒绝错误载荷、空页和非文本资源。
fn parse_page(response: &HttpResponse, source: &str) -> Result<Page, AgentError> {
    if response.body.len() > MAX_BYTES { return Err(upstream("网页超过 2 MiB 上限")); }
    let text = std::str::from_utf8(&response.body).map_err(|_| upstream("网页正文需要 UTF-8 编码"))?;
    let mime = response.header("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let raw = text.trim_start_matches('\u{feff}').trim();
    let mut page = if mime.ends_with("json") || raw.starts_with(['{', '[']) {
        json_page(&serde_json::from_str(raw)?, source)?
    } else if matches!(mime.as_str(), "" | "text/html" | "application/xhtml+xml" | "text/plain" | "text/markdown") {
        html_page(raw, source, mime.starts_with("text/") && mime != "text/html")
    } else { return Err(upstream("网页类型不支持正文读取")); };
    if page.body.trim().is_empty() || page.body.contains('\0') || page.body.len() > MAX_BYTES {
        return Err(upstream("网页正文为空、无效或超限"));
    }
    page.partial |= detect_truncation(&page.body, 0).truncated;
    page.title = page.title.chars().filter(|ch| !ch.is_control()).take(120).collect();
    if page.title.trim().is_empty() { page.title = "网页正文".into(); }
    Ok(page)
}

/// 先检查业务错误及声明来源，再提取正文。
fn json_page(value: &Value, source: &str) -> Result<Page, AgentError> {
    if value["ok"] == false || value["success"] == false || !value["error"].is_null()
        || (!value["errors"].is_null() && value["errors"].as_array().is_none_or(|items| !items.is_empty())) {
        return Err(upstream("网页返回业务错误，未获取正文"));
    }
    let row = match value.get("results") {
        None => value,
        Some(rows) => rows.as_array().and_then(|rows| rows.iter().find(|r| r["url"] == source || r["final_url"] == source || r["finalUrl"] == source))
            .ok_or_else(|| upstream("响应没有对应请求的正文"))?,
    };
    if row["ok"] == false || row["success"] == false || !row["error"].is_null()
        || (!row["errors"].is_null() && row["errors"].as_array().is_none_or(|items| !items.is_empty())) {
        return Err(upstream("网页返回业务错误，未获取正文"));
    }
    for item in [value, row] {
        for key in ["final_url", "finalUrl", "url"] {
            if let Some(url) = item.get(key) {
                academic(url.as_str().ok_or_else(|| upstream("无效网页来源"))?)?;
            }
        }
    }
    let parsed = parse_web_fetch_response(&json!({"results":[row]}), source, &HostWhitelist::academic_defaults())
        .map_err(|err| upstream(&err.to_string()))?;
    let final_url = row["finalUrl"].as_str().or_else(|| value["final_url"].as_str())
        .or_else(|| value["finalUrl"].as_str()).unwrap_or(&parsed.final_url);
    Ok(Page { title: parsed.title, source: academic(final_url)?, body: parsed.markdown,
        partial: parsed.truncation.truncated || row["partial"] == true || row["truncated"] == true
            || value["partial"] == true || value["truncated"] == true })
}

/// 仅提取文字，忽略脚本、样式和资源地址。
fn html_page(raw: &str, source: &str, plain: bool) -> Page {
    use litboard_reader_epub::xhtml_to_text;
    let mut title = String::new();
    let body = if plain { raw.to_owned() } else {
        let lower = raw.to_ascii_lowercase();
        if let Some(start) = lower.find("<title")
            && let Some((_, rest)) = lower[start..].split_once('>')
            && let Some(end) = rest.find("</title>") {
            let offset = lower.len() - rest.len();
            title = xhtml_to_text(&raw[offset..offset + end]);
        }
        xhtml_to_text(raw)
    };
    Page { title, source: source.into(), body, partial: false }
}

/// 返回有效错误而非可归档的正文。
fn upstream(reason: &str) -> AgentError { AgentError::UpstreamError(reason.into()) }

/// 按字符续读，仅为首块归档传递完整正文。
pub(crate) fn fetch(http: &dyn HttpClient, cache: &Cache, args: &Value, session: &str, cancel: &CancelToken) -> Result<Value, AgentError> {
    let url = academic(args["url"].as_str().ok_or_else(|| AgentError::InvalidInput("缺少必填参数 url".into()))?)?;
    let offset = args["offset"].as_u64().unwrap_or_default() as usize;
    let cached = (offset > 0).then(|| cache.lookup(session, &url)).flatten();
    let page = match cached {
        Some(page) => page,
        None => {
            let page = Arc::new(download(http, &url, cancel)?);
            cancel.check()?;
            cache.insert(session, &url, page.clone());
            page
        }
    };
    let mut receipt = window(&page, &url, offset, args["budget"].as_u64().unwrap_or(10000) as usize)?;
    if offset > 0 || (args["paperId"].is_null() && args["saveToSession"] != true) { return Ok(receipt); }
    if page.partial { return Err(upstream("页面疑似截断，未登记快照")); }
    receipt["body"] = json!(page.body);
    Ok(receipt)
}

/// 为归档回执预留空间，按转义后长度裁切。
fn window(page: &Page, url: &str, offset: usize, budget: usize) -> Result<Value, AgentError> {
    let total = page.body.chars().count();
    if offset > total { return Err(AgentError::InvalidInput("offset 超出正文长度".into())); }
    let mut result = json!({"ok":true,"url":url,"status":200,"title":page.title,"finalUrl":page.source,
        "partial":page.partial,"totalLength":total,"offset":offset,"nextOffset":null,"truncated":true,
        "text":"","markdownExcerpt":""});
    let mut available = budget.saturating_sub(result.to_string().chars().count() + 32);
    let mut excerpt = String::new();
    for ch in page.body.chars().skip(offset).take(WINDOW) {
        let cost = match ch { '"' | '\\' | '\n' | '\r' | '\t' => 4, ch if ch.is_control() => 12, _ => 2 };
        if cost > available { break; }
        available -= cost;
        excerpt.push(ch);
    }
    if excerpt.is_empty() && offset < total { return Err(AgentError::BudgetExceeded("网页回执预算不足".into())); }
    let next = offset + excerpt.chars().count();
    if next < total { result["nextOffset"] = json!(next); }
    result["truncated"] = json!(page.partial || next < total);
    result["text"] = json!(excerpt);
    result["markdownExcerpt"] = json!(excerpt);
    Ok(result)
}

#[cfg(test)]
#[path = "web_page_tests.rs"]
mod tests;
