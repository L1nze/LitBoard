//! PubScholar 通过 OpenAIRE 共享数据集提供的真实题录。
use super::utils;
use crate::discovery::{DiscoverySource, normalize_chinese_work};
use crate::error::ResearchError;
use crate::models::ResearchWork;
use crate::discovery_cn::encode_query;
use serde_json::Value;

pub(super) const API_URL: &str = "https://api.openaire.eu/graph/v4/research-products";
/// OpenAIRE 公开数据源 ID，不是访问密钥。
pub(super) const SOURCE_ID: &str = "openaire____::5b0a44e9440d46c9597500f1bbfd2643";

/// 构造限定 PubScholar 数据集的检索地址。
pub(super) fn query_url(base: &str, query: &str, limit: usize) -> String {
    format!("{base}?search={}&filter={}&page_size={}", encode_query(query), encode_query(&format!("collectedFrom.key:{SOURCE_ID}")), limit.clamp(1,20))
}

/// 构造 PubScholar 响应结构错误。
fn invalid() -> ResearchError { ResearchError::InvalidInput("OpenAIRE 返回的 PubScholar 题录结构无法识别".into()) }

/// 明确区分真正零命中、坏结构及未能解析的非零结果。
pub(super) fn parse_results(raw: &Value, limit: usize) -> Result<Vec<ResearchWork>, ResearchError> {
    let rows = raw.get("results").and_then(Value::as_array).ok_or_else(invalid)?;
    let total = raw.pointer("/header/numFound").and_then(Value::as_u64).ok_or_else(invalid)?;
    if total < rows.len() as u64 { return Err(invalid()); }
    let works: Vec<_> = rows.iter().take(limit).filter_map(record).collect();
    if total > 0 && works.is_empty() { return Err(invalid()); }
    Ok(works)
}

/// 只取 PubScholar 版本的 DOI 和链接，保留全局记录的共同题录字段。
pub(super) fn record(raw: &Value) -> Option<ResearchWork> {
    let title = utils::clean(raw,&["mainTitle"]);
    let id = utils::values(&raw["originalIds"]).into_iter().find_map(|id| id.strip_prefix("pubscholar:").filter(|v| !v.is_empty()).map(str::to_owned))?;
    if title.is_empty() { return None; }
    let native_id = encode_query(&id);
    let instances: Vec<_> = raw["instances"].as_array().into_iter().flatten().filter(|i| i.pointer("/collectedFrom/key").and_then(Value::as_str) == Some(SOURCE_ID)).collect();
    let journal = &raw["container"];
    let (page_url, oa_url, is_oa, doi) = links(&instances);
    let (pubdate, year) = utils::publication_date(&utils::first(raw,&["publicationDate"]));
    let mut issns = utils::field_issns(journal);
    for issn in utils::field_issns(raw) { if !issns.contains(&issn) { issns.push(issn); } }
    let work = ResearchWork { title, doi, authors: utils::authors(raw,&["authors"]), abstract_text: utils::clean(raw,&["descriptions"]),
        pubdate, year, source_name: utils::clean(journal,&["name"]), work_type: "article".into(), issns,
        page_url, oa_url, is_oa, lang: utils::language(&utils::first(&raw["language"],&["code"])), keywords: keywords(raw), ..Default::default() };
    let normalized = normalize_chinese_work(DiscoverySource::PubScholar, &native_id, work);
    (!normalized.extra_ids.is_empty()).then_some(normalized)
}

/// 提取明确标注为关键词的主题字段。
fn keywords(raw: &Value) -> Vec<String> {
    raw["subjects"].as_array().into_iter().flatten().filter_map(|item| {
        let subject = item.get("subject")?;
        (subject["scheme"].as_str()? == "keyword").then(|| utils::clean(subject,&["value"]))
    }).filter(|s| !s.is_empty()).collect()
}

/// 提取共享版本的详情页、开放 PDF 和 DOI。
fn links(instances: &[&Value]) -> (String, String, bool, String) {
    let mut page = String::new();
    let mut pdf = String::new();
    let mut doi = String::new();
    let mut oa = false;
    for instance in instances {
        let open = explicitly_open(&instance["accessRight"]);
        oa |= open;
        if doi.is_empty() {
            doi = instance["alternateIdentifiers"].as_array().into_iter().flatten().filter(|id| utils::first(id,&["scheme"]).eq_ignore_ascii_case("doi"))
                .map(|id| utils::doi(&utils::first(id,&["value"]))).find(|id| !id.is_empty()).unwrap_or_default();
        }
        for url in utils::values(&instance["urls"]).iter().filter_map(|url| utils::safe_url(url)) {
            let parsed = litboard_net::parse_url(&url).ok();
            if doi.is_empty() && parsed.as_ref().is_some_and(|u| matches!(u.host.as_str(), "doi.org"|"dx.doi.org")) { doi = utils::doi(&url); }
            let is_pdf = parsed.as_ref().is_some_and(|u| u.path_lower().ends_with(".pdf") || u.path_lower().contains("/pdf/"));
            if open && is_pdf && pdf.is_empty() { pdf = url.clone(); }
            if page.is_empty() && !is_pdf { page = url; }
        }
    }
    if page.is_empty() && !doi.is_empty() { page = format!("https://doi.org/{doi}"); }
    (page,pdf,oa,doi)
}

/// 确认版本的访问权声明明确为开放获取。
fn explicitly_open(raw: &Value) -> bool {
    let mut declared = if raw.is_object() { [utils::first(raw,&["code"]),utils::first(raw,&["label"])].to_vec() } else { vec![raw.as_str().unwrap_or("").into()] };
    declared.retain(|s|!s.is_empty());
    !declared.is_empty() && declared.iter().all(|s|matches!(s.to_ascii_lowercase().as_str(),"open"|"open access"|"oa"))
}
