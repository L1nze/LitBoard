//! 中文学术源检索（PubScholar / CNKI / 万方）、OpenAlex 实体补全与 Scopus 检索实现。

#[path = "chinese_sources.rs"]
mod sources;
use crate::discovery::{DiscoverySource, normalize_chinese_work};
use crate::error::ResearchError;
use crate::models::{AuthorEntry, EvidenceProviders, ExtId, ResearchWork};
use crate::normalize::normalize_doi;
use litboard_net::{CancelToken, HttpClient, HttpRequest};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// OpenAlex 学术实体自动补全条目（作者 / 机构 / 期刊 / 概念）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutocompleteEntity {
    /// OpenAlex 实体短 ID（如 `A5023888391`）。
    pub id: String,
    /// 实体标准名称。
    pub display_name: String,
    /// 实体类型（`authors` / `institutions` / `sources` / `concepts`）。
    pub entity_type: String,
    /// 辅助辨识提示（如所属机构/国家/ISSN）。
    pub hint: String,
    /// 论文产出总数。
    pub works_count: i64,
    /// 累计被引总数。
    pub cited_by_count: i64,
}

/// 判断查询文本是否包含中文汉字（用于自动路由中文学术源）。
pub fn contains_cjk(text: &str) -> bool {
    text.chars().any(|c| matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF))
}

/// 发起带自定义请求头的 GET JSON 请求。
pub(crate) fn get_json_with_headers(
    http: &dyn HttpClient,
    url: &str,
    user_agent: &str,
    extra: &[(&str, &str)],
    cancel: &CancelToken,
) -> Result<Value, ResearchError> {
    let mut req = HttpRequest::get(url);
    req.headers.insert("User-Agent".into(), user_agent.into());
    req.headers.insert("Accept".into(), "application/json".into());
    for &(k, v) in extra {
        if !v.trim().is_empty() {
            req.headers.insert(k.into(), v.trim().into());
        }
    }
    let resp = http.send(&req, cancel).map_err(|e| ResearchError::WebFetchBlocked(e.to_string()))?;
    serde_json::from_slice(&resp.body).map_err(ResearchError::from)
}

/// 调用 OpenAlex `/autocomplete/{authors|institutions|sources|concepts}` 补全学术实体。
pub(crate) fn fetch_openalex_autocomplete(
    http: &dyn HttpClient,
    openalex_base: &str,
    user_agent: &str,
    entity_type: &str,
    query: &str,
    limit: usize,
    cancel: &CancelToken,
) -> Result<Vec<AutocompleteEntity>, ResearchError> {
    let kind = normalize_entity_kind(entity_type)?;
    let url = format!("{openalex_base}/autocomplete/{kind}?q={}&per-page={}", encode_query(query), limit.clamp(1, 20));
    let json = get_json_with_headers(http, &url, user_agent, &[], cancel)?;
    let rows = json.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(rows.into_iter().filter_map(|item| parse_autocomplete_item(kind, &item)).collect())
}

/// 通过 Elsevier Scopus Search API 检索并归一化为 `ResearchWork` 列表。
#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_scopus_works(
    http: &dyn HttpClient,
    scopus_base: &str,
    api_key: &str,
    user_agent: &str,
    query: &str,
    limit: usize,
    year_from: Option<i32>,
    year_to: Option<i32>,
    cancel: &CancelToken,
) -> Result<Vec<ResearchWork>, ResearchError> {
    let mut expr = format!("TITLE-ABS-KEY({query})");
    if let Some(y1) = year_from { expr.push_str(&format!(" AND PUBYEAR > {}", y1 - 1)); }
    if let Some(y2) = year_to { expr.push_str(&format!(" AND PUBYEAR < {}", y2 + 1)); }
    let url = format!("{scopus_base}/content/search/scopus?query={}&count={}", encode_query(&expr), limit.clamp(1, 25));
    let json = get_json_with_headers(http, &url, user_agent, &[("X-ELS-APIKey", api_key)], cancel)?;
    let rows = json.pointer("/search-results/entry").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(rows.iter().filter_map(normalize_scopus_entry).collect())
}

/// 检索中文文献或提示浏览器验证。
pub(crate) fn fetch_chinese_works(
    http: &dyn HttpClient,
    source: DiscoverySource,
    base_url: &str,
    user_agent: &str,
    query: &str,
    limit: usize,
    cancel: &CancelToken,
) -> Result<Vec<ResearchWork>, ResearchError> {
    let url = sources::query_url(source, base_url, query, limit)?;
    let page = browser_search(source, query).unwrap_or_default();
    let blocked = || ResearchError::WebFetchBlocked(format!(
        "{} 未提供公开结果，请在浏览器打开 {page} 完成登录或验证", source.as_str()));
    let json = get_json_with_headers(http, &url, user_agent, &[], cancel).map_err(|err| match err {
        ResearchError::WebFetchBlocked(ref msg) if !["401","403","429"].iter().any(|c| msg.contains(c)) => err,
        _ => blocked(),
    })?;
    if json["captcha"] == true || json["captcha"].is_string() || json["needLogin"] == true || json["code"] == 403 { return Err(blocked()); }
    if json["success"] == false || !json["error"].is_null() { return Err(blocked()); }
    let arr = extract_cn_records(&json).ok_or_else(blocked)?;
    let works: Vec<_> = arr.iter().filter_map(|item| parse_chinese_record(source, item)).take(limit).collect();
    if works.is_empty() && !arr.is_empty() { return Err(blocked()); }
    Ok(works)
}

/// 校验并归一化 OpenAlex 自动补全实体类型名称。
fn normalize_entity_kind(raw: &str) -> Result<&'static str, ResearchError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "author" | "authors" => Ok("authors"),
        "institution" | "institutions" => Ok("institutions"),
        "source" | "sources" | "journal" | "venue" => Ok("sources"),
        "concept" | "concepts" | "topic" | "topics" => Ok("concepts"),
        other => Err(ResearchError::InvalidInput(format!("不支持的补全实体类型：{other}（可选 authors/institutions/sources/concepts）"))),
    }
}

/// 解析单条 OpenAlex 自动补全 JSON 对象。
fn parse_autocomplete_item(kind: &str, item: &Value) -> Option<AutocompleteEntity> {
    let name = item.get("display_name").and_then(Value::as_str)?.trim().to_string();
    if name.is_empty() { return None; }
    let raw_id = item.get("id").and_then(Value::as_str).unwrap_or("");
    let short_id = raw_id.rsplit('/').next().unwrap_or(raw_id).to_string();
    Some(AutocompleteEntity {
        id: short_id, display_name: name, entity_type: kind.into(),
        hint: item.get("hint").and_then(Value::as_str).unwrap_or("").trim().into(),
        works_count: item.get("works_count").and_then(Value::as_i64).unwrap_or(0),
        cited_by_count: item.get("cited_by_count").and_then(Value::as_i64).unwrap_or(0),
    })
}

/// 将 Scopus `search-results.entry` 条目归一化为 `ResearchWork`。
fn normalize_scopus_entry(raw: &Value) -> Option<ResearchWork> {
    let title = raw.get("dc:title").and_then(Value::as_str)?.trim().to_string();
    if title.is_empty() { return None; }
    let doi = normalize_doi(raw.get("prism:doi").and_then(Value::as_str).unwrap_or(""));
    let year = raw.get("prism:coverDate").and_then(Value::as_str).and_then(|s| s.get(..4)).and_then(|y| y.parse::<i32>().ok());
    let creator = raw.get("dc:creator").and_then(Value::as_str).unwrap_or("").trim();
    let authors = if creator.is_empty() { Vec::new() } else { vec![AuthorEntry { name: creator.into(), orcid: None }] };
    let eid = raw.get("eid").and_then(Value::as_str).unwrap_or("").trim();
    let extra_ids = if eid.is_empty() { Vec::new() } else { vec![ExtId { kind: "scopus".into(), value: eid.into() }] };
    let abs = raw.get("dc:description").and_then(Value::as_str).unwrap_or("").trim().to_string();
    Some(ResearchWork {
        id: if eid.is_empty() { String::new() } else { format!("scopus:{eid}") },
        doi, title, year, authors,
        source_name: raw.get("prism:publicationName").and_then(Value::as_str).unwrap_or("").trim().into(),
        abstract_text: abs.clone(),
        cited_by: raw.get("citedby-count").and_then(Value::as_str).and_then(|s| s.parse().ok())
            .or_else(|| raw.get("citedby-count").and_then(Value::as_i64)).unwrap_or(0),
        page_url: raw.get("prism:url").and_then(Value::as_str).unwrap_or("").into(),
        extra_ids,
        evidence_providers: EvidenceProviders { abstract_provider: (!abs.is_empty()).then(|| "scopus".into()), snippet_provider: None },
        ..ResearchWork::default()
    })
}

/// 从中文学术源常见 JSON 载荷路径中提取记录数组。
fn extract_cn_records(json: &Value) -> Option<&[Value]> {
    if let Some(rows) = json.as_array() { return Some(rows); }
    for ptr in ["/documents", "/data/rows", "/rows", "/data/items", "/results", "/data/records", "/data/list", "/data", "/items", "/records"] {
        if let Some(arr) = json.pointer(ptr).and_then(Value::as_array) {
            return Some(arr);
        }
    }
    None
}

/// 规范化中文文献字段。
fn parse_chinese_record(source: DiscoverySource, raw: &Value) -> Option<ResearchWork> {
    let normalized = sources::fields(source, raw);
    let raw = normalized.as_ref().unwrap_or(raw);
    let title = raw.get("title").or_else(|| raw.get("Title")).or_else(|| raw.get("articleTitle")).and_then(Value::as_str)?.trim().to_string();
    if title.is_empty() { return None; }
    let native_id = raw.get("id").or_else(|| raw.get("filename")).or_else(|| raw.get("articleId")).or_else(|| raw.get("gch"))
        .and_then(Value::as_str).unwrap_or("");
    let year = raw.get("year").or_else(|| raw.get("pubYear"))
        .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.get(..4)?.parse().ok())))
        .and_then(|y| i32::try_from(y).ok()).filter(|y| (1..=9999).contains(y));
    let authors = extract_cn_authors(raw);
    let work = ResearchWork {
        doi: raw.get("doi").or_else(|| raw.get("DOI")).and_then(Value::as_str).unwrap_or("").into(),
        title, year, authors,
        source_name: raw.get("journal").or_else(|| raw.get("source")).or_else(|| raw.get("venue"))
            .and_then(Value::as_str).unwrap_or("").trim().into(),
        abstract_text: raw.get("abstract").or_else(|| raw.get("summary")).and_then(Value::as_str).unwrap_or("").trim().into(),
        cited_by: raw.get("citedBy").or_else(|| raw.get("citations")).and_then(Value::as_i64).unwrap_or(0),
        page_url: raw.get("url").and_then(Value::as_str).filter(|s|
            litboard_net::validate_url(s, litboard_net::UrlPolicy::PublicHttpsOnly).is_ok()).unwrap_or("").into(),
        ..ResearchWork::default()
    };
    Some(normalize_chinese_work(source, native_id, work))
}

/// 兼容字符串数组或分号/逗号分隔的中文作者字段。
fn extract_cn_authors(raw: &Value) -> Vec<AuthorEntry> {
    if let Some(arr) = raw.get("authors").and_then(Value::as_array) {
        return arr.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
            .map(|name| AuthorEntry { name: name.into(), orcid: None }).collect();
    }
    raw.get("authors").or_else(|| raw.get("author")).and_then(Value::as_str).unwrap_or("")
        .split([';', '；', ',', '，']).map(str::trim).filter(|s| !s.is_empty())
        .map(|name| AuthorEntry { name: name.into(), orcid: None }).collect()
}

/// 轻量 RFC-3986 查询参数编码。
pub(crate) fn encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 2);
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 四个来源均保留标题、年份与作者。
#[test]
fn chinese_records() {
    use DiscoverySource::*;
    for source in [Cqvip, Wanfang, PubScholar, Cnki] {
        let data = serde_json::json!({"data":{"rows":[{"articleTitle":"研究","articleId":"42","year":"2025","author":"王明"}]}});
        let work = parse_chinese_record(source, &extract_cn_records(&data).unwrap()[0]).unwrap();
        assert_eq!(work.title, "研究");
        assert_eq!(work.year, Some(2025));
        assert_eq!(work.authors[0].name, "王明");
    }
}

/// 返回用户手动检索入口，不尝试解验证码。
pub(crate) fn browser_search(source: DiscoverySource, query: &str) -> Option<String> {
    let base = match source {
        DiscoverySource::PubScholar => return Some("https://pubscholar.cn/".into()),
        DiscoverySource::Cnki => "https://kns.cnki.net/kns8s/search?classid=WD0FTY92&korder=SU&language=CHS&uniplatform=NZKPT&kw=",
        DiscoverySource::Wanfang => "https://s.wanfangdata.com.cn/paper?q=",
        DiscoverySource::Cqvip => return Some("https://qikan.cqvip.com/".into()),
        _ => return None,
    };
    Some(format!("{base}{}", encode_query(query)))
}
