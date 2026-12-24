//! 中文学术源检索（PubScholar / CNKI / 万方）、学术实体补全与公共题录解析。

#[path = "chinese_page.rs"]
pub mod page;
#[path = "chinese_sources.rs"]
mod sources;
#[path = "chinese_record_utils.rs"]
mod utils;
#[path = "chinese_pubscholar.rs"]
mod pubscholar;
#[path = "chinese_wanfang.rs"]
mod wanfang;
#[path = "chinese_records.rs"]
mod records;
pub(crate) use utils::{issns as source_issns, safe_url as source_url, doi as source_doi, values as source_values, publication_date as source_date};
use crate::discovery::DiscoverySource;
use crate::error::ResearchError;
use crate::discovery_live::coverage::FetchedSource;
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
    text.chars().any(|c| matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F | 0x30000..=0x323AF))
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
    if !(200..300).contains(&resp.status) {
        return Err(ResearchError::WebFetchBlocked(format!("学术源 HTTP {}", resp.status)));
    }
    serde_json::from_slice(&resp.body).map_err(ResearchError::from)
}

/// 检索中文文献或提供可继续操作的浏览器指引。
#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_chinese_works(
    http: &dyn HttpClient,
    source: DiscoverySource,
    base_url: &str,
    user_agent: &str,
    request: &crate::DiscoveryQuery,
    limit: usize,
    cancel: &CancelToken,
    document_type: Option<&str>,
    wanfang_key: &str,
) -> Result<FetchedSource, ResearchError> {
    let query = request.query.trim();
    let years = request.year_from.zip(request.year_to);
    sources::fetch(sources::Request { http, source, base_url, user_agent, query, years, limit, cancel, document_type, wanfang_key })
}

/// 校验并归一化 OpenAlex 自动补全实体类型名称。
pub(crate) fn normalize_entity_kind(raw: &str) -> Result<&'static str, ResearchError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "author" | "authors" => Ok("authors"),
        "institution" | "institutions" => Ok("institutions"),
        "source" | "sources" | "journal" | "venue" => Ok("sources"),
        "concept" | "concepts" | "topic" | "topics" => Ok("concepts"),
        "publisher" | "publishers" => Ok("publishers"),
        "funder" | "funders" => Ok("funders"),
        other => Err(ResearchError::InvalidInput(format!("不支持的补全实体类型：{other}（可选 authors/institutions/sources/concepts/publishers/funders）"))),
    }
}

/// 解析单条 OpenAlex 自动补全 JSON 对象。
pub(crate) fn parse_autocomplete_item(kind: &str, item: &Value) -> Option<AutocompleteEntity> {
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

/// 具备文献类别的公开浏览器检索地址。
pub(crate) fn browser_search_for(source: DiscoverySource, query: &crate::DiscoveryQuery, document_type: Option<&str>) -> Option<String> {
    sources::browser_search(source, &query.query, document_type, query.year_from.zip(query.year_to))
}
