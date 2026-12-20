//! 多源文献发现解析（OpenAlex、CrossRef、Semantic Scholar、中文源）与跨源去重合并。

use crate::models::{AuthorEntry, EvidenceProviders, ExtId, ResearchWork};
use crate::normalize::{
    abstract_from_inverted_index, generate_local_id, normalize_chinese_id, normalize_doi,
    openalex_work_id, strip_jats_html,
};
pub use crate::discovery_merge::merge_discovery_results;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

/// 支持的文献发现来源渠道。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoverySource {
    /// OpenAlex（原生 `W...` 身份）。
    OpenAlex,
    /// CrossRef DOI 注册库。
    Crossref,
    /// Semantic Scholar。
    SemanticScholar,
    /// 中国知网（CNKI）。
    Cnki,
    /// 万方数据。
    Wanfang,
    /// 维普（CQVIP）。
    Cqvip,
    /// PubScholar 公益学术平台。
    PubScholar,
}

impl DiscoverySource {
    /// 返回渠道的规范化小写名称。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAlex => "openalex",
            Self::Crossref => "crossref",
            Self::SemanticScholar => "semanticscholar",
            Self::Cnki => "cnki",
            Self::Wanfang => "wanfang",
            Self::Cqvip => "cqvip",
            Self::PubScholar => "pubscholar",
        }
    }
}

/// 跨源去重合并后的候选记录，附带命中渠道清单。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedCandidate {
    /// 合并后的标准调研记录（保留 `W...` 优先身份或分配 `local:`）。
    pub work: ResearchWork,
    /// 本次检索命中该论文的全部来源渠道。
    pub found_in: Vec<DiscoverySource>,
}

/// 将 OpenAlex `/works` JSON 对象规范化为 `ResearchWork`。
pub fn normalize_openalex_work(raw: &Value) -> ResearchWork {
    let id = openalex_work_id(raw.get("id").and_then(Value::as_str).unwrap_or(""));
    let doi_raw = raw
        .get("doi")
        .and_then(Value::as_str)
        .or_else(|| raw.pointer("/ids/doi").and_then(Value::as_str))
        .unwrap_or("");
    let inverted: HashMap<String, Vec<usize>> = raw
        .get("abstract_inverted_index")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let abstract_text = abstract_from_inverted_index(&inverted);
    let authors = extract_openalex_authors(raw);
    let refs = extract_string_array(raw.get("referenced_works"))
        .into_iter()
        .map(|s| openalex_work_id(&s))
        .filter(|s| !s.is_empty())
        .collect();
    ResearchWork {
        id,
        doi: normalize_doi(doi_raw),
        title: raw.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string(),
        year: raw.get("publication_year").and_then(Value::as_i64).map(|y| y as i32),
        pubdate: raw.get("publication_date").and_then(Value::as_str).unwrap_or("").chars().take(10).collect(),
        work_type: raw.get("type").and_then(Value::as_str).unwrap_or("").to_string(),
        source_name: raw.pointer("/primary_location/source/display_name").and_then(Value::as_str).unwrap_or("").to_string(),
        abstract_text: abstract_text.clone(),
        page_url: raw.pointer("/primary_location/landing_page_url").and_then(Value::as_str).unwrap_or("").to_string(),
        cited_by: raw.get("cited_by_count").and_then(Value::as_i64).unwrap_or(0),
        is_oa: raw.pointer("/open_access/is_oa").and_then(Value::as_bool).unwrap_or(false),
        oa_url: raw.pointer("/best_oa_location/pdf_url").or_else(|| raw.pointer("/open_access/oa_url")).and_then(Value::as_str).unwrap_or("").to_string(),
        authors,
        refs,
        evidence_providers: EvidenceProviders {
            abstract_provider: (!abstract_text.is_empty()).then(|| "openalex".to_string()),
            snippet_provider: None,
        },
        ..ResearchWork::default()
    }
}

/// 将 CrossRef `/works` message item 规范化为 `ResearchWork`。
pub fn normalize_crossref_work(raw: &Value) -> ResearchWork {
    let doi = normalize_doi(raw.get("DOI").and_then(Value::as_str).unwrap_or(""));
    let title = raw.pointer("/title/0").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let abstract_text = strip_jats_html(raw.get("abstract").and_then(Value::as_str).unwrap_or(""));
    let year = raw
        .pointer("/issued/date-parts/0/0")
        .or_else(|| raw.pointer("/published-online/date-parts/0/0"))
        .and_then(Value::as_i64)
        .map(|y| y as i32);
    let source_name = raw.pointer("/container-title/0").and_then(Value::as_str).unwrap_or("").to_string();
    let authors = raw
        .get("author")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let full = format!(
                        "{} {}",
                        a.get("given").and_then(Value::as_str).unwrap_or(""),
                        a.get("family").and_then(Value::as_str).unwrap_or("")
                    )
                    .trim()
                    .to_string();
                    (!full.is_empty()).then_some(AuthorEntry { name: full, orcid: None })
                })
                .collect()
        })
        .unwrap_or_default();
    ResearchWork {
        id: String::new(),
        doi: doi.clone(),
        title,
        year,
        work_type: map_crossref_type(raw.get("type").and_then(Value::as_str).unwrap_or("")),
        source_name,
        abstract_text: abstract_text.clone(),
        page_url: if doi.is_empty() { String::new() } else { format!("https://doi.org/{doi}") },
        cited_by: raw.get("is-referenced-by-count").and_then(Value::as_i64).unwrap_or(0),
        authors,
        evidence_providers: EvidenceProviders {
            abstract_provider: (!abstract_text.is_empty()).then(|| "crossref".to_string()),
            snippet_provider: None,
        },
        ..ResearchWork::default()
    }
}

/// 将 Semantic Scholar paper JSON 规范化为 `ResearchWork`（`tldr` 仅写入 `snippet`）。
pub fn normalize_s2_work(raw: &Value) -> ResearchWork {
    let s2_id = raw.get("paperId").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let doi = normalize_doi(raw.pointer("/externalIds/DOI").and_then(Value::as_str).unwrap_or(""));
    let abstract_text = raw.get("abstract").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let snippet = raw.pointer("/tldr/text").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let mut extra_ids = Vec::new();
    if !s2_id.is_empty() {
        extra_ids.push(ExtId { kind: "s2".to_string(), value: s2_id });
    }
    ResearchWork {
        id: String::new(),
        doi,
        title: raw.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string(),
        year: raw.get("year").and_then(Value::as_i64).map(|y| y as i32),
        source_name: raw.pointer("/journal/name").or_else(|| raw.get("venue")).and_then(Value::as_str).unwrap_or("").to_string(),
        abstract_text: abstract_text.clone(),
        snippet: snippet.clone(),
        page_url: raw.get("url").and_then(Value::as_str).unwrap_or("").to_string(),
        cited_by: raw.get("citationCount").and_then(Value::as_i64).unwrap_or(0),
        oa_url: raw.pointer("/openAccessPdf/url").and_then(Value::as_str).unwrap_or("").to_string(),
        is_oa: raw.pointer("/openAccessPdf/url").and_then(Value::as_str).is_some_and(|u| !u.is_empty()),
        extra_ids,
        evidence_providers: EvidenceProviders {
            abstract_provider: (!abstract_text.is_empty()).then(|| "semanticscholar".to_string()),
            snippet_provider: (!snippet.is_empty()).then(|| "semanticscholar".to_string()),
        },
        ..ResearchWork::default()
    }
}

/// 将中文学术来源（知网/万方/维普/PubScholar）记录规范化为 `ResearchWork`（保留原生编号与 `local:` 兜底身份）。
pub fn normalize_chinese_work(source: DiscoverySource, native_id: &str, mut work: ResearchWork) -> ResearchWork {
    let kind = source.as_str();
    let norm = normalize_chinese_id(kind, native_id);
    if !norm.is_empty() {
        let ext = ExtId { kind: kind.to_string(), value: norm };
        if !work.extra_ids.contains(&ext) {
            work.extra_ids.push(ext);
        }
    }
    work.doi = normalize_doi(&work.doi);
    if work.id.trim().is_empty() {
        work.id = generate_local_id();
    }
    if !work.abstract_text.trim().is_empty() && work.evidence_providers.abstract_provider.is_none() {
        work.evidence_providers.abstract_provider = Some(kind.to_string());
    }
    if !work.snippet.trim().is_empty() && work.evidence_providers.snippet_provider.is_none() {
        work.evidence_providers.snippet_provider = Some(kind.to_string());
    }
    work
}

/// 提取 OpenAlex 作者数组。
fn extract_openalex_authors(raw: &Value) -> Vec<AuthorEntry> {
    raw.get("authorships")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(50)
                .filter_map(|item| {
                    let name = item
                        .get("raw_author_name")
                        .and_then(Value::as_str)
                        .or_else(|| item.pointer("/author/display_name").and_then(Value::as_str))
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    (!name.is_empty()).then_some(AuthorEntry { name, orcid: None })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 提取 JSON 字符串数组。
fn extract_string_array(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).map(String::from).collect())
        .unwrap_or_default()
}

/// 映射 CrossRef 文献类型到标准类型名。
fn map_crossref_type(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "journal-article" => "article",
        "posted-content" => "preprint",
        "monograph" | "edited-book" => "book",
        other => other,
    }
    .to_string()
}
