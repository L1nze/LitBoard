//! 科研网页抓取结果结构化：学术域白名单守卫、HTTP 200 错误解析、安全链接过滤与摘要截断检测。

use crate::error::ResearchError;
use crate::models::{AuthorEntry, EvidenceProviders, ResearchWork};
use crate::normalize::normalize_doi;
use litboard_net::{HostWhitelist, UrlPolicy, validate_url};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 网页搜索归一化条目（区分 page_url 与 pdf_url、venue 与 site_name、abstract 与 snippet）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchItem {
    /// 页面标题。
    pub title: String,
    /// 网页落地地址（非 PDF 直链）。
    pub page_url: String,
    /// 可选 PDF 直链。
    pub pdf_url: String,
    /// 网页检索片段（绝不冒充真实摘要）。
    pub snippet: String,
    /// 真实摘要（若有）。
    pub abstract_text: String,
    /// 站点名称。
    pub site_name: String,
    /// 期刊或会议名。
    pub venue: String,
    /// 作者姓名列表。
    pub authors: Vec<String>,
    /// 发表年份。
    pub year: Option<i32>,
    /// 被引量。
    pub citations: i64,
    /// 规范化 DOI。
    pub doi: String,
    /// 推断的条目类型（`article` 或 `web` 等）。
    pub entry_type: String,
    /// 摘要截断检测结果。
    pub truncation: TruncationInfo,
}

/// 摘要或片段截断检测信息。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TruncationInfo {
    /// 是否检测到明显截断。
    pub truncated: bool,
    /// 截断原因描述（空字符串表示未截断）。
    pub reason: String,
}

/// 结构化网页抓取结果（已校验落点学术域与安全链接）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredWebFetch {
    /// 重定向后的最终落地学术 URL。
    pub final_url: String,
    /// 提取的页面标题。
    pub title: String,
    /// 提取的摘要或页面描述。
    pub description: String,
    /// 正文 Markdown。
    pub markdown: String,
    /// 从正文或载荷中提取并校验过的安全 HTTPS 链接集合。
    pub safe_links: Vec<String>,
    /// 摘要/描述截断检测结果。
    pub truncation: TruncationInfo,
}

/// 校验 URL 是否合法且落在公开学术域白名单内。
pub fn check_academic_url(raw_url: &str, whitelist: &HostWhitelist) -> Result<String, ResearchError> {
    let parsed = validate_url(raw_url, UrlPolicy::PublicHttpsOnly)
        .map_err(|e| ResearchError::WebFetchBlocked(e.to_string()))?;
    whitelist
        .check(&parsed.host)
        .map_err(|e| ResearchError::WebFetchBlocked(e.to_string()))?;
    Ok(parsed.raw)
}

/// 检测摘要或片段是否存在截断（省略号结尾、显式截断提示或超长截断）。
pub fn detect_truncation(text: &str, max_expected_chars: usize) -> TruncationInfo {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return TruncationInfo::default();
    }
    if trimmed.ends_with("...") || trimmed.ends_with('…') || trimmed.ends_with("[...]") {
        return TruncationInfo {
            truncated: true,
            reason: "末尾出现省略号，摘要可能已被上游截断".to_string(),
        };
    }
    if trimmed.contains("[已截断") || trimmed.to_ascii_lowercase().contains("read more") {
        return TruncationInfo {
            truncated: true,
            reason: "包含截断或展开全文提示".to_string(),
        };
    }
    if max_expected_chars > 0 && trimmed.chars().count() >= max_expected_chars {
        return TruncationInfo {
            truncated: true,
            reason: format!("达到长度上限（{max_expected_chars} 字符）"),
        };
    }
    TruncationInfo::default()
}

/// 解析抓取接口的 JSON 载荷：先判 HTTP 200 内 `errors[]`，再验 `final_url` 未越域并提取安全链接。
pub fn parse_web_fetch_response(
    payload: &Value,
    requested_url: &str,
    whitelist: &HostWhitelist,
) -> Result<StructuredWebFetch, ResearchError> {
    if let Some(first_err) = payload.get("errors").and_then(Value::as_array).and_then(|a| a.first()) {
        let msg = first_err
            .get("error")
            .or_else(|| first_err.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("上游返回 errors[] 抓取失败");
        return Err(ResearchError::WebFetchBlocked(msg.to_string()));
    }
    let results = payload.get("results").and_then(Value::as_array).ok_or_else(|| {
        ResearchError::WebFetchBlocked("抓取响应缺少 results 数组".to_string())
    })?;
    let hit = results
        .iter()
        .find(|r| {
            r.get("url").and_then(Value::as_str) == Some(requested_url)
                || r.get("final_url").and_then(Value::as_str) == Some(requested_url)
        })
        .or_else(|| results.first())
        .ok_or_else(|| ResearchError::WebFetchBlocked("上游未返回正文".to_string()))?;
    let markdown = hit.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    if markdown.trim().is_empty() {
        return Err(ResearchError::WebFetchBlocked("抓取正文为空".to_string()));
    }
    let final_raw = hit
        .get("final_url")
        .or_else(|| hit.get("url"))
        .and_then(Value::as_str)
        .unwrap_or(requested_url);
    let final_url = check_academic_url(final_raw, whitelist)?;
    let description = hit.get("description").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let title = hit.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let safe_links = extract_safe_links(hit, &markdown);
    let truncation = detect_truncation(&description, 2000);
    Ok(StructuredWebFetch { final_url, title, description, markdown, safe_links, truncation })
}

/// 规范化网页搜索响应，过滤非法链接并分别保留摘要、片段与 PDF 直链。
pub fn normalize_web_search_response(payload: &Value) -> Vec<WebSearchItem> {
    let Some(list) = payload.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter().filter_map(parse_single_search_item).collect()
}

/// 解析单条网页搜索条目。
fn parse_single_search_item(item: &Value) -> Option<WebSearchItem> {
    let title = item.get("title").and_then(Value::as_str)?.trim().to_string();
    let raw_url = pick_str(item, &["url", "link", "page_url", "landing_page_url"]);
    let page_url = validate_url(&raw_url, UrlPolicy::PublicHttpsOnly).ok()?.raw;
    if title.is_empty() {
        return None;
    }
    let pdf_raw = pick_str(item, &["pdf_url", "pdfUrl", "oa_pdf_url"]);
    let pdf_url = validate_url(&pdf_raw, UrlPolicy::PublicHttpsOnly).map(|u| u.raw).unwrap_or_default();
    let snippet = pick_str(item, &["snippet", "description"]);
    let abstract_text = pick_str(item, &["abstract", "abstract_text"]);
    let venue = pick_str(item, &["venue", "journal", "journal_name"]);
    let site_name = pick_str(item, &["site_name", "domain", "source"]);
    let doi = normalize_doi(&pick_str(item, &["doi", "doi_url"]));
    let year = item.get("year").and_then(Value::as_i64).filter(|&y| (1001..10000).contains(&y)).map(|y| y as i32);
    let citations = item.get("citation_count").or_else(|| item.get("citations")).and_then(Value::as_i64).unwrap_or(0).max(0);
    let entry_type = if !doi.is_empty() || !pdf_url.is_empty() || !venue.is_empty() { "article" } else { "web" }.to_string();
    let truncation = detect_truncation(if abstract_text.is_empty() { &snippet } else { &abstract_text }, 2000);
    Some(WebSearchItem {
        title,
        page_url,
        pdf_url,
        snippet,
        abstract_text,
        site_name,
        venue,
        authors: extract_web_authors(item),
        year,
        citations,
        doi,
        entry_type,
        truncation,
    })
}

/// 将网页搜索条目转为调研库入库草稿（不将 `snippet` 混入 `abstract_text`）。
pub fn work_from_web_item(item: &WebSearchItem) -> ResearchWork {
    ResearchWork {
        id: String::new(),
        doi: item.doi.clone(),
        title: item.title.clone(),
        year: item.year,
        work_type: item.entry_type.clone(),
        source_name: if !item.venue.is_empty() { item.venue.clone() } else { item.site_name.clone() },
        abstract_text: item.abstract_text.clone(),
        snippet: item.snippet.clone(),
        page_url: item.page_url.clone(),
        oa_url: item.pdf_url.clone(),
        is_oa: !item.pdf_url.is_empty(),
        cited_by: item.citations,
        authors: item.authors.iter().map(|n| AuthorEntry { name: n.clone(), orcid: None }).collect(),
        evidence_providers: EvidenceProviders {
            abstract_provider: (!item.abstract_text.is_empty()).then(|| "web".to_string()),
            snippet_provider: (!item.snippet.is_empty()).then(|| "web".to_string()),
        },
        ..ResearchWork::default()
    }
}

/// 从抓取结果字段与 Markdown 文本提取仅含公网 HTTPS 的安全链接。
fn extract_safe_links(hit: &Value, markdown: &str) -> Vec<String> {
    let mut raw_links: Vec<String> = hit
        .get("links")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).map(String::from).collect())
        .unwrap_or_default();
    for part in markdown.split('(').skip(1) {
        if let Some(url) = part.split(')').next() {
            raw_links.push(url.trim().to_string());
        }
    }
    let mut safe = Vec::new();
    for raw in raw_links {
        if let Ok(parsed) = validate_url(&raw, UrlPolicy::PublicHttpsOnly)
            && !safe.contains(&parsed.raw)
        {
            safe.push(parsed.raw);
        }
    }
    safe
}

/// 从多候选 JSON 字段名中取第一个非空字符串。
fn pick_str(obj: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(s) = obj.get(*key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    String::new()
}

/// 提取网页条目中的作者名数组。
fn extract_web_authors(item: &Value) -> Vec<String> {
    item.get("authors")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.as_str().or_else(|| a.get("name").and_then(Value::as_str)))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}
