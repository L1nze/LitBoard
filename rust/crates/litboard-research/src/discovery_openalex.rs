//! 在明确启用时访问 OpenAlex 语义检索，精确身份解析独立于语义模式。

use super::{
    DiscoveryQuery, DiscoveryReport, DiscoverySource, LiveDiscoveryClient, ResearchError,
    ResearchWork, SourceFetchStatus, build_year_filter, encode_query, merge_discovery_results,
    normalize_crossref_work, normalize_doi, normalize_openalex_work,
};
use super::coverage::{FetchedSource, count};
use super::SourceCoverage;
use crate::{normalize_title_key, openalex_work_id};
use litboard_net::{CancelToken, HostThrottle, HostThrottlePolicy, SystemClock, ThrottlePermit};
#[path = "discovery_openalex/filtered.rs"]
mod filtered;
use serde_json::Value;
use std::sync::OnceLock;

impl LiveDiscoveryClient {
    /// 仅本次查询或本轮对话允许使用语义接口。
    pub fn with_semantic_access(mut self, allow: bool) -> Self {
        self.semantic_allowed = allow;
        self
    }

    /// 绑定宿主提供的学术检索凭据。
    pub fn with_service_keys(mut self, openalex: &str, s2: &str, elsevier: &str) -> Self {
        self.openalex_key = openalex.trim().to_owned();
        if !s2.trim().is_empty() {
            self.s2_api_key = s2.trim().to_owned();
        }
        if !elsevier.trim().is_empty() {
            self.scopus_api_key = elsevier.trim().to_owned();
            self.scopus_explicit_key = false;
        }
        self
    }

    /// 服务端语义检索只向 OpenAlex 发出一次请求。
    pub fn search_semantic(
        &self,
        q: &DiscoveryQuery,
        cancel: &CancelToken,
    ) -> Result<DiscoveryReport, ResearchError> {
        self.check_semantic_query(q.query.trim())?;
        if q.sources.iter().any(|s| *s != DiscoverySource::OpenAlex) {
            return Err(ResearchError::InvalidInput(
                "语义检索仅支持 OpenAlex".into(),
            ));
        }
        let _permit = semantic_permit(cancel)?;
        let fetched = self.openalex_results("search.semantic", q, cancel)?;
        let source = DiscoverySource::OpenAlex;
        let status = SourceFetchStatus { source, count: fetched.works.len(), error: None, issue: None, browser_url: None, coverage: fetched.coverage };
        let candidates = merge_discovery_results(fetched.works.into_iter().map(|w| (source, w)).collect());
        Ok(DiscoveryReport {
            candidates,
            statuses: vec![status],
        })
    }

    /// 新旧语义入口共享显式授权及字符限制。
    fn check_semantic_query(&self, text: &str) -> Result<(), ResearchError> {
        if !self.semantic_allowed {
            return Err(ResearchError::InvalidInput(
                "未选择本轮 OpenAlex 语义检索".into(),
            ));
        }
        if text.is_empty() || text.chars().count() > 1500 {
            return Err(ResearchError::InvalidInput(
                "OpenAlex 语义检索需要 1 至 1500 个字符".into(),
            ));
        }
        Ok(())
    }

    /// 关键词和语义参数互斥，空年份不发过滤条件。
    pub(super) fn openalex_results(&self, key: &str, q: &DiscoveryQuery, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        let limit = q.per_source.clamp(1, 50);
        let mut url = format!("{}/works?{key}={}&per-page={limit}", self.openalex_base, encode_query(q.query.trim()));
        if let Some(f) = build_year_filter(q.year_from, q.year_to) {
            url.push_str("&filter=");
            url.push_str(&f);
        }
        let json = self.openalex_json(&url, cancel)?;
        cancel.check().map_err(cancel_error)?;
        let rows = json["results"].as_array().ok_or_else(|| ResearchError::InvalidInput("OpenAlex 缺少结果列表".into()))?;
        let coverage = SourceCoverage::page(rows.len(), count(&json["meta"]["count"]), None);
        let works = rows.iter().map(normalize_openalex_work).filter(|w| !w.title.is_empty()).take(limit).collect();
        Ok(FetchedSource { works, coverage })
    }

    /// 核对 DOI 并在 OpenAlex 落空时补查。
    pub fn lookup_doi(&self, doi: &str, cancel: &CancelToken) -> Result<Option<ResearchWork>, ResearchError> {
        let norm = normalize_doi(doi);
        if norm.is_empty() { return Ok(None); }
        let oa = format!("{}/works/https://doi.org/{}", self.openalex_base, encode_query(&norm));
        let openalex = self.exact_json(&oa, "OpenAlex", cancel)
            .and_then(|raw| exact_doi(raw, &norm, false));
        if let Ok(Some(work)) = openalex { return Ok(Some(work)); }
        cancel.check().map_err(cancel_error)?;
        let cr = format!("{}/works/{}", self.crossref_base, encode_query(&norm));
        let crossref = self.exact_json(&cr, "Crossref", cancel)
            .and_then(|raw| exact_doi(raw, &norm, true));
        crossref.and_then(|result| match result {
            Some(work) => Ok(Some(work)),
            None => openalex,
        })
    }

    /// 解析 OpenAlex ID、DOI 或唯一精确标题。
    pub fn resolve_work(&self, raw: &str, cancel: &CancelToken) -> Result<Option<ResearchWork>, ResearchError> {
        if !normalize_doi(raw).is_empty() { return self.lookup_doi(raw, cancel); }
        let id = openalex_work_id(raw);
        if !id.is_empty() {
            let url = format!("{}/works/{id}", self.openalex_base);
            let Some(raw) = self.exact_json(&url, "OpenAlex", cancel)? else { return Ok(None); };
            let work = normalize_openalex_work(&raw);
            if work.id.is_empty() || work.title.is_empty() {
                return Err(ResearchError::WebFetchBlocked("OpenAlex 未返回有效题录".into()));
            }
            return Ok((work.id == id).then_some(work));
        }
        let q = DiscoveryQuery { query: raw.into(), sources: vec![DiscoverySource::OpenAlex],
            per_source: 10, year_from: None, year_to: None };
        let title = normalize_title_key(raw);
        let mut matched = self.openalex_results("search", &q, cancel)?.works.into_iter()
            .filter(|work| normalize_title_key(&work.title) == title);
        let first = matched.next();
        if matched.next().is_some() {
            return Err(ResearchError::InvalidInput("存在多条同名文献，请提供 DOI 或 OpenAlex ID".into()));
        }
        Ok(first)
    }
}

/// 只有有效且匹配的题录可作 DOI 查询结果。
fn exact_doi(raw: Option<Value>, doi: &str, crossref: bool) -> Result<Option<ResearchWork>, ResearchError> {
    let Some(raw) = raw else { return Ok(None); };
    let work = if crossref { normalize_crossref_work(&raw["message"]) } else { normalize_openalex_work(&raw) };
    if work.doi.is_empty() || work.title.is_empty() {
        return Err(ResearchError::WebFetchBlocked("DOI 查询未返回有效题录".into()));
    }
    Ok((work.doi == doi).then_some(work))
}

/// 两个语义入口和所有客户端共用进程级节流许可。
fn semantic_permit(cancel: &CancelToken) -> Result<ThrottlePermit, ResearchError> {
    static RATE: OnceLock<HostThrottle> = OnceLock::new();
    let limiter = RATE.get_or_init(|| {
        HostThrottle::new(HostThrottlePolicy {
            concurrency: 1,
            min_interval_ms: 1000,
        })
    });
    limiter
        .acquire("api.openalex.org", &SystemClock, cancel)
        .map_err(cancel_error)
}

/// 将取消信息转换为调研库调用错误。
fn cancel_error(error: litboard_net::NetError) -> ResearchError {
    ResearchError::InvalidInput(error.to_string())
}
