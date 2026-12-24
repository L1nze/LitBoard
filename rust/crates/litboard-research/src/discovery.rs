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

#[path = "discovery_sources.rs"]
mod sources;
pub use sources::DiscoverySource;

/// 旧版默认国际来源，中文查询再增加知网和万方。
pub(crate) fn resolve_sources(query: &str, requested: &[DiscoverySource]) -> Vec<DiscoverySource> {
    use DiscoverySource::*;
    if requested.is_empty() {
        let mut sources = vec![OpenAlex, Crossref, Arxiv, Pubmed, Preprints];
        if crate::discovery_cn::contains_cjk(query) {
            sources.extend([Cnki, Wanfang]);
        }
        return sources;
    }
    let mut sources = Vec::new();
    for &source in requested {
        if !sources.contains(&source) { sources.push(source); }
    }
    sources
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

/// 规范化 OpenAlex 题录并保留语种。
pub fn normalize_openalex_work(raw: &Value) -> ResearchWork {
    let abstract_text = openalex_abstract(raw);
    let evidence_providers = evidence("openalex", &abstract_text, "");
    ResearchWork {
        id: openalex_work_id(raw.get("id").and_then(Value::as_str).unwrap_or("")),
        doi: openalex_doi(raw),
        title: raw.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string(),
        year: raw.get("publication_year").and_then(Value::as_i64).map(|y| y as i32),
        pubdate: raw.get("publication_date").and_then(Value::as_str).unwrap_or("").chars().take(10).collect(),
        lang: raw["language"].as_str().unwrap_or_default().into(),
        work_type: raw.get("type").and_then(Value::as_str).unwrap_or("").to_string(),
        issns: publication_issns(raw, &["/primary_location/source/issn_l", "/primary_location/source/issn"]),
        source_id: raw.pointer("/primary_location/source/id").and_then(Value::as_str).unwrap_or("").into(),
        source_name: raw.pointer("/primary_location/source/display_name").and_then(Value::as_str).unwrap_or("").to_string(),
        abstract_text,
        page_url: raw.pointer("/primary_location/landing_page_url").and_then(Value::as_str).unwrap_or("").to_string(),
        cited_by: raw.get("cited_by_count").and_then(Value::as_i64).unwrap_or(0),
        is_oa: raw.pointer("/open_access/is_oa").and_then(Value::as_bool).unwrap_or(false),
        oa_url: raw.pointer("/best_oa_location/pdf_url").or_else(|| raw.pointer("/open_access/oa_url")).and_then(Value::as_str).unwrap_or("").to_string(),
        authors: extract_openalex_authors(raw),
        refs: openalex_refs(raw),
        evidence_providers,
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
    let evidence_providers = evidence("crossref", &abstract_text, "");
    ResearchWork {
        id: String::new(),
        doi: doi.clone(),
        title,
        year,
        work_type: map_crossref_type(raw.get("type").and_then(Value::as_str).unwrap_or("")),
        source_name,
        issns: publication_issns(raw, &["/ISSN"]),
        abstract_text,
        page_url: if doi.is_empty() { String::new() } else { format!("https://doi.org/{doi}") },
        cited_by: raw.get("is-referenced-by-count").and_then(Value::as_i64).unwrap_or(0),
        authors: extract_crossref_authors(raw),
        evidence_providers,
        ..ResearchWork::default()
    }
}

/// 规范化语义学者题录并区分摘要和片段。
pub fn normalize_s2_work(raw: &Value) -> ResearchWork {
    let abstract_text = raw["abstract"].as_str().unwrap_or_default().trim().to_owned();
    let snippet = raw["tldr"]["text"].as_str().unwrap_or_default().trim().to_owned();
    let evidence_providers = evidence("semanticscholar", &abstract_text, &snippet);
    let oa_url = raw["openAccessPdf"]["url"].as_str().unwrap_or_default().trim().to_owned();
    let doi = normalize_doi(raw["externalIds"]["DOI"].as_str().unwrap_or_default());
    ResearchWork {
        title: raw["title"].as_str().unwrap_or_default().trim().into(), doi,
        year: raw["year"].as_i64().map(|y| y as i32),
        pubdate: raw["publicationDate"].as_str().unwrap_or_default().chars().take(10).collect(),
        work_type: s2_work_type(raw).into(), authors: s2_authors(raw),
        issns: publication_issns(raw, &["/journal/issn", "/externalIds/ISSN"]),
        source_name: raw.pointer("/journal/name").or_else(|| raw.get("venue")).and_then(Value::as_str).unwrap_or("").into(),
        abstract_text, snippet, evidence_providers,
        page_url: raw["url"].as_str().unwrap_or_default().into(),
        cited_by: raw["citationCount"].as_i64().unwrap_or(0),
        is_oa: !oa_url.is_empty(), oa_url, extra_ids: s2_identifiers(raw),
        ..ResearchWork::default()
    }
}

/// 保留 S2 返回的可关联原生编号。
fn s2_identifiers(raw: &Value) -> Vec<ExtId> {
    [("s2","/paperId"),("pmid","/externalIds/PubMed"),("pmcid","/externalIds/PubMedCentral"),("ppr","/externalIds/PPR")]
        .into_iter().filter_map(|(kind, path)| {
            let value = crate::normalize::normalize_ext_value(kind, raw.pointer(path)?.as_str()?);
            (!value.is_empty()).then(|| ExtId { kind: kind.into(), value })
        }).collect()
}

/// 根据 S2 明示的类型建立规范映射。
fn s2_work_type(raw: &Value) -> &'static str {
    let types: Vec<_> = raw["publicationTypes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    [("Review","review"),("Conference","proceedings-article"),("JournalArticle","article"),
        ("Book","book"),("Dataset","dataset"),("Preprint","preprint"),("PostedContent","preprint")]
        .into_iter().find(|(name,_)| types.iter().any(|value| value.eq_ignore_ascii_case(name))).map_or("", |(_,kind)| kind)
}

/// 保留 S2 作者的原始署名顺序。
fn s2_authors(raw: &Value) -> Vec<AuthorEntry> {
    raw["authors"].as_array().into_iter().flatten().filter_map(|row| {
        let name = row["name"].as_str()?.trim();
        (!name.is_empty()).then(|| AuthorEntry { name: name.into(), orcid: None })
    }).take(50).collect()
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

/// 从 OpenAlex 顶层或编号字段规范化 DOI。
fn openalex_doi(raw: &Value) -> String {
    normalize_doi(raw.get("doi").and_then(Value::as_str)
        .or_else(|| raw.pointer("/ids/doi").and_then(Value::as_str)).unwrap_or(""))
}

/// 组装 OpenAlex 原摘要。
fn openalex_abstract(raw: &Value) -> String {
    let inverted: HashMap<String, Vec<usize>> = raw.get("abstract_inverted_index")
        .and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    abstract_from_inverted_index(&inverted)
}

/// 提取 OpenAlex 的引用标识。
fn openalex_refs(raw: &Value) -> Vec<String> {
    extract_string_array(raw.get("referenced_works")).into_iter()
        .map(|id| openalex_work_id(&id)).filter(|id| !id.is_empty()).collect()
}

/// 区分原摘要和检索片段的证据来源。
fn evidence(source: &str, abstract_text: &str, snippet: &str) -> EvidenceProviders {
    EvidenceProviders {
        abstract_provider: (!abstract_text.is_empty()).then(|| source.to_owned()),
        snippet_provider: (!snippet.is_empty()).then(|| source.to_owned()),
    }
}

/// 保留 Crossref 署名次序并提取作者。
fn extract_crossref_authors(raw: &Value) -> Vec<AuthorEntry> {
    raw.get("author").and_then(Value::as_array).into_iter().flatten().filter_map(|author| {
        let full = format!("{} {}", author.get("given").and_then(Value::as_str).unwrap_or(""),
            author.get("family").and_then(Value::as_str).unwrap_or("")).trim().to_owned();
        (!full.is_empty()).then_some(AuthorEntry { name: full, orcid: None })
    }).collect()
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

/// 整理不同来源中的期刊标识并保序去重。
fn publication_issns(raw: &Value, paths: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for value in paths.iter().filter_map(|path| raw.pointer(path)) {
        for item in value.as_array().map_or(std::slice::from_ref(value), Vec::as_slice) {
            if let Some(issn) = item.as_str().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 16)
                && !out.iter().any(|v: &String| v.eq_ignore_ascii_case(issn)) { out.push(issn.to_owned()); }
        }
    }
    out
}
