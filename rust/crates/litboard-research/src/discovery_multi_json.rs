//! Crossref 与 Semantic Scholar 的 search_multi 专用检索语义及日期补全。

use super::{LiveDiscoveryClient, MultiRequest, check_cancel, invalid, dates};
use crate::discovery_live::{SourceCoverage, coverage::{FetchedSource, count}};
use crate::{ResearchError, ResearchWork, ExtId, discovery::{normalize_crossref_work, normalize_s2_work}, discovery_cn::encode_query, normalize::strip_jats_html};
use litboard_net::CancelToken;
use serde_json::Value;

impl LiveDiscoveryClient {
    /// 按题名、文献类型和日期从 Crossref 检索。
    pub(super) fn multi_crossref(&self, req: &MultiRequest<'_>, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        let mut filter = "type:journal-article,type:proceedings-article,type:posted-content".to_string();
        if let Some(window) = &req.window {
            filter.push_str(&format!(",from-pub-date:{},until-pub-date:{}",window.start,window.end));
        }
        let url = format!("{}/works?query.title={}&rows={}&filter={filter}", self.crossref_base, encode_query(req.query), req.limit);
        let data = self.get_json(&url, false, cancel)?;
        let rows = page_items(&data, "/message/items", "/message/total-results", "Crossref")?;
        check_cancel(cancel)?;
        let coverage = SourceCoverage::page(rows.len(), count(&data["message"]["total-results"]), None);
        let works = rows.iter().take(req.limit).filter_map(crossref_work).collect();
        Ok(FetchedSource { works, coverage })
    }

    /// 按关键词及年份范围检索语义学者候选题录。
    pub(super) fn multi_s2(&self, req: &MultiRequest<'_>, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        let fields = "paperId,title,year,publicationDate,venue,journal,abstract,citationCount,externalIds,openAccessPdf,url,authors,tldr,publicationTypes";
        let fetched = if req.window.is_some() { (req.limit * 5).min(100) } else { req.limit };
        let mut url = format!("{}/paper/search?query={}&limit={fetched}&fields={fields}", self.s2_base, encode_query(req.query));
        if let Some(window) = &req.window { url.push_str(&format!("&year={}-{}",&window.start[..4],&window.end[..4])); }
        let data = self.get_json(&url, true, cancel)?;
        let rows = page_items(&data, "/data", "/total", "Semantic Scholar")?;
        check_cancel(cancel)?;
        let coverage = SourceCoverage::page(rows.len(), count(&data["total"]), count(&data["next"]).map(|_| true));
        let works = rows.iter().take(fetched).filter_map(s2_work).collect();
        Ok(FetchedSource { works, coverage })
    }
}

/// 明确零命中允许省略结果列表；坏响应单独报告失败。
fn page_items<'a>(data: &'a Value, path: &str, count: &str, source: &str) -> Result<&'a [Value], ResearchError> {
    let total = match data.pointer(count).filter(|value| !value.is_null()) {
        None => None,
        Some(value) => Some(value.as_u64().or_else(|| value.as_str()?.parse().ok())
            .ok_or_else(|| invalid(format!("{source} 返回无效结果数量")))?),
    };
    match data.pointer(path).filter(|value| !value.is_null()) {
        None if total == Some(0) => Ok(&[]),
        Some(value) => value.as_array().filter(|items|total.is_none_or(|n|n>=items.len() as u64))
            .map(Vec::as_slice).ok_or_else(|| invalid(format!("{source} 返回无效结果列表"))),
        None => Err(invalid(format!("{source} 缺少结果列表"))),
    }
}

/// 转换 Crossref 题录并补齐合法出版日期。
fn crossref_work(raw: &Value) -> Option<ResearchWork> {
    let mut work = normalize_crossref_work(raw);
    work.title = strip_jats_html(&work.title);
    if work.title.is_empty() || work.doi.is_empty() { return None; }
    let date = ["published","issued","published-online","published-print"].iter()
        .filter_map(|key| raw.get(*key)?.pointer("/date-parts/0")?.as_array())
        .filter_map(|parts| parts.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
        .find_map(|parts| dates::date_parts(&parts));
    if let Some(date) = date { set_date(&mut work, date); }
    Some(work)
}

/// 补充语义学者题录的身份、日期、作者及类别。
fn s2_work(raw: &Value) -> Option<ResearchWork> {
    let mut work = normalize_s2_work(raw);
    if work.title.is_empty() { return None; }
    if let Some(arxiv) = raw.pointer("/externalIds/ArXiv").and_then(Value::as_str).and_then(arxiv_alias) {
        work.extra_ids.push(ExtId { kind:"arxiv".into(), value:arxiv });
    }
    if work.doi.is_empty() && work.extra_ids.is_empty() { return None; }
    let date = raw.get("publicationDate").and_then(Value::as_str).and_then(dates::canonical_date)
        .or_else(|| raw.get("year").and_then(Value::as_u64).and_then(|year| dates::date_parts(&[year])));
    if let Some(date) = date { set_date(&mut work, date); }
    if work.work_type.is_empty() { work.work_type = "article".into(); }
    Some(work)
}

/// 同步更新题录的出版日期和年份。
fn set_date(work: &mut ResearchWork, date: String) {
    work.year = date[..4].parse().ok();
    work.pubdate = date;
}

/// 同一 arXiv 原生编号跨版本保持一致。
fn arxiv_alias(value: &str) -> Option<String> {
    let id = value.trim();
    let id = id.rsplit_once('v').filter(|(_,version)| !version.is_empty() && version.bytes().all(|b|b.is_ascii_digit())).map_or(id, |(base,_)|base);
    let valid = id.split_once('.').is_some_and(|(a,b)| a.len()==4 && matches!(b.len(),4|5) && a.bytes().all(|c|c.is_ascii_digit()) && b.bytes().all(|c|c.is_ascii_digit()))
        || id.split_once('/').is_some_and(|(a,b)| !a.is_empty() && a.bytes().all(|c|c.is_ascii_alphabetic() || matches!(c,b'-'|b'.')) && b.len()==7 && b.bytes().all(|c|c.is_ascii_digit()));
    valid.then(|| id.to_owned())
}
