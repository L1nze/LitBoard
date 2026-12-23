//! 真实多源学术文献联网发现客户端（OpenAlex / CrossRef / Semantic Scholar / Europe PMC / PubScholar）。

use crate::discovery::{
    DiscoverySource, MergedCandidate, merge_discovery_results, normalize_crossref_work,
    normalize_openalex_work, normalize_s2_work,
};
use crate::discovery_cn::{
    AutocompleteEntity, contains_cjk, encode_query, fetch_chinese_works,
    fetch_openalex_autocomplete, fetch_scopus_works, get_json_with_headers,
};
use crate::error::ResearchError;
use crate::models::ResearchWork;
use crate::normalize::normalize_doi;
use litboard_net::{CancelToken, HttpClient};
use serde_json::Value;
use std::sync::Arc;

/// 跨源检索请求参数。
#[derive(Debug, Clone)]
pub struct DiscoveryQuery {
    /// 检索关键词。
    pub query: String,
    /// 指定来源渠道（为空时自动按中英文选择默认开放学术源）。
    pub sources: Vec<DiscoverySource>,
    /// 单源返回数量上限（1..=25，默认 10）。
    pub per_source: usize,
    /// 可选起始年份（含）。
    pub year_from: Option<i32>,
    /// 可选结束年份（含）。
    pub year_to: Option<i32>,
}

/// 单个渠道检索状态摘要。
#[derive(Debug, Clone)]
pub struct SourceFetchStatus {
    /// 来源渠道。
    pub source: DiscoverySource,
    /// 命中条数。
    pub count: usize,
    /// 若该渠道失败，附带简短错误说明（单源失败不阻断其他源）。
    pub error: Option<String>,
    /// 遇到验证时供用户手动访问的公开地址。
    pub browser_url: Option<String>,
}

/// 多源检索合并结果。
#[derive(Debug, Clone)]
pub struct DiscoveryReport {
    /// 去重合并后的候选文献列表。
    pub candidates: Vec<MergedCandidate>,
    /// 各渠道执行状态与命中数。
    pub statuses: Vec<SourceFetchStatus>,
}

/// 可配置端点的多源学术文献联网客户端（支持注入真实 `LiveHttpClient` 或本机测试桩）。
#[derive(Clone)]
pub struct LiveDiscoveryClient {
    http: Arc<dyn HttpClient>,
    openalex_base: String,
    crossref_base: String,
    s2_base: String,
    pubscholar_base: String,
    cnki_base: String,
    wanfang_base: String,
    cqvip_base: String,
    scopus_base: String,
    s2_api_key: String,
    scopus_api_key: String,
    user_agent: String,
}

impl LiveDiscoveryClient {
    /// 使用官方开放学术端点构造联网发现客户端。
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self {
            http,
            openalex_base: "https://api.openalex.org".into(),
            crossref_base: "https://api.crossref.org".into(),
            s2_base: "https://api.semanticscholar.org/graph/v1".into(),
            pubscholar_base: std::env::var("LITBOARD_PUBSCHOLAR_BASE").unwrap_or_else(|_| "https://api.openaire.eu/graph/v4/research-products".into()),
            cnki_base: std::env::var("LITBOARD_CNKI_BASE").unwrap_or_else(|_| "https://kns.cnki.net/kns8s/search".into()),
            cqvip_base: std::env::var("LITBOARD_CQVIP_BASE").unwrap_or_else(|_| "https://qikan.cqvip.com/Qikan/Search/Index".into()),
            wanfang_base: std::env::var("LITBOARD_WANFANG_BASE").unwrap_or_else(|_| "https://s.wanfangdata.com.cn/paper".into()),
            scopus_base: std::env::var("LITBOARD_SCOPUS_BASE").unwrap_or_else(|_| "https://api.elsevier.com".into()),
            s2_api_key: std::env::var("S2_API_KEY").unwrap_or_default(),
            scopus_api_key: std::env::var("LITBOARD_ELSEVIER_API_KEY")
                .or_else(|_| std::env::var("ELSEVIER_API_KEY"))
                .or_else(|_| std::env::var("SCOPUS_API_KEY"))
                .unwrap_or_default(),
            user_agent: "LitBoard-Rust/0.2 (mailto:research@litboard.local)".into(),
        }
    }

    /// 覆写三个主要学术源 Base URL（专供本机 `127.0.0.1` 端到端测试）。
    pub fn with_endpoints(mut self, openalex: String, crossref: String, s2: String) -> Self {
        self.openalex_base = openalex.trim_end_matches('/').into();
        self.crossref_base = crossref.trim_end_matches('/').into();
        self.s2_base = s2.trim_end_matches('/').into();
        self
    }

    /// 覆写中文学术源（PubScholar / CNKI / 万方）Base URL（支持本地回环测试）。
    pub fn with_cn_endpoints(mut self, pubscholar: String, cnki: String, wanfang: String) -> Self {
        self.pubscholar_base = pubscholar.trim_end_matches('/').into();
        self.cnki_base = cnki.trim_end_matches('/').into();
        self.wanfang_base = wanfang.trim_end_matches('/').into();
        self
    }

    /// 配置 Scopus Base URL 与 Elsevier API Key。
    pub fn with_scopus(mut self, base: String, api_key: String) -> Self {
        self.scopus_base = base.trim_end_matches('/').into();
        self.scopus_api_key = api_key;
        self
    }

    /// 返回当前已配置的 Elsevier / Scopus API Key（未配置时为空）。
    pub fn scopus_api_key(&self) -> &str {
        &self.scopus_api_key
    }

    /// 调用 OpenAlex 自动补全作者 / 机构 / 期刊 / 概念实体。
    pub fn autocomplete_entity(
        &self,
        entity_type: &str,
        query: &str,
        limit: usize,
        cancel: &CancelToken,
    ) -> Result<Vec<AutocompleteEntity>, ResearchError> {
        let q = query.trim();
        if q.is_empty() {
            return Err(ResearchError::InvalidInput("补全关键词不能为空".into()));
        }
        fetch_openalex_autocomplete(self.http.as_ref(), &self.openalex_base, &self.user_agent, entity_type, q, limit, cancel)
    }

    /// 使用 Elsevier API Key 检索 Scopus 学术库并返回标准 `ResearchWork` 列表。
    pub fn search_scopus(
        &self,
        query: &str,
        limit: usize,
        year_from: Option<i32>,
        year_to: Option<i32>,
        cancel: &CancelToken,
    ) -> Result<Vec<ResearchWork>, ResearchError> {
        if self.scopus_api_key.trim().is_empty() {
            return Err(ResearchError::InvalidInput("尚未配置 Elsevier / Scopus API Key".into()));
        }
        fetch_scopus_works(
            self.http.as_ref(), &self.scopus_base, &self.scopus_api_key, &self.user_agent,
            query.trim(), limit, year_from, year_to, cancel,
        )
    }

    /// 检索多源并合并结果。
    pub fn search(&self, q: &DiscoveryQuery, cancel: &CancelToken) -> Result<DiscoveryReport, ResearchError> {
        let query = q.query.trim();
        if query.is_empty() {
            return Err(ResearchError::InvalidInput("检索关键词不能为空".into()));
        }
        let sources = resolve_sources(query, &q.sources);
        let limit = q.per_source.clamp(1, 25);
        let mut batches = Vec::new();
        let mut statuses = Vec::new();
        for src in sources {
            cancel.check().map_err(|e| ResearchError::InvalidInput(e.to_string()))?;
            match self.fetch_source(src, query, limit, q.year_from, q.year_to, cancel) {
                Ok(works) => {
                    statuses.push(SourceFetchStatus { source: src, count: works.len(), error: None, browser_url: None });
                    for w in works.into_iter().take(limit) {
                        batches.push((src, w));
                    }
                }
                Err(err) => {
                    let browser_url = crate::discovery_cn::browser_search(src, query);
                    statuses.push(SourceFetchStatus { source: src, count: 0, error: Some(err.to_string()), browser_url });
                }
            }
        }
        Ok(DiscoveryReport { candidates: merge_discovery_results(batches), statuses })
    }

    /// 按 DOI 通过 OpenAlex 或 CrossRef 回填单篇文献摘要与元数据。
    pub fn lookup_doi(&self, doi: &str, cancel: &CancelToken) -> Result<Option<ResearchWork>, ResearchError> {
        let norm = normalize_doi(doi);
        if norm.is_empty() {
            return Ok(None);
        }
        let oa_url = format!("{}/works/https://doi.org/{}", self.openalex_base, encode_query(&norm));
        if let Ok(json) = self.get_json(&oa_url, false, cancel)
            && json.get("title").and_then(Value::as_str).is_some()
        {
            return Ok(Some(normalize_openalex_work(&json)));
        }
        let cr_url = format!("{}/works/{}", self.crossref_base, encode_query(&norm));
        if let Ok(json) = self.get_json(&cr_url, false, cancel)
            && let Some(msg) = json.get("message")
        {
            return Ok(Some(normalize_crossref_work(msg)));
        }
        Ok(None)
    }

    /// 请求指定渠道。
    fn fetch_source(&self, src: DiscoverySource, query: &str, limit: usize, year_from: Option<i32>, year_to: Option<i32>, cancel: &CancelToken) -> Result<Vec<ResearchWork>, ResearchError> {
        match src {
            DiscoverySource::OpenAlex => self.fetch_openalex(query, limit, year_from, year_to, cancel),
            DiscoverySource::Crossref => self.fetch_crossref(query, limit, year_from, year_to, cancel),
            DiscoverySource::SemanticScholar => self.fetch_s2(query, limit, year_from, year_to, cancel),
            DiscoverySource::PubScholar => fetch_chinese_works(self.http.as_ref(), src, &self.pubscholar_base, &self.user_agent, query, limit, cancel),
            DiscoverySource::Cnki => fetch_chinese_works(self.http.as_ref(), src, &self.cnki_base, &self.user_agent, query, limit, cancel),
            DiscoverySource::Wanfang => fetch_chinese_works(self.http.as_ref(), src, &self.wanfang_base, &self.user_agent, query, limit, cancel),
            DiscoverySource::Cqvip => fetch_chinese_works(self.http.as_ref(), src, &self.cqvip_base,
                &self.user_agent, query, limit, cancel),
        }
    }

    /// 检索 OpenAlex `/works`。
    fn fetch_openalex(&self, query: &str, limit: usize, year_from: Option<i32>, year_to: Option<i32>, cancel: &CancelToken) -> Result<Vec<ResearchWork>, ResearchError> {
        let mut url = format!("{}/works?search={}&per-page={limit}", self.openalex_base, encode_query(query));
        if let Some(f) = build_year_filter(year_from, year_to) { url.push_str("&filter="); url.push_str(&f); }
        let json = self.get_json(&url, false, cancel)?;
        let rows = json.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(rows.iter().map(normalize_openalex_work).filter(|w| !w.title.is_empty()).collect())
    }

    /// 检索 CrossRef `/works`。
    fn fetch_crossref(&self, query: &str, limit: usize, year_from: Option<i32>, year_to: Option<i32>, cancel: &CancelToken) -> Result<Vec<ResearchWork>, ResearchError> {
        let mut url = format!("{}/works?query={}&rows={limit}", self.crossref_base, encode_query(query));
        if let Some(y) = year_from {
            url.push_str(&format!("&filter=from-pub-date:{y}"));
            if let Some(yt) = year_to { url.push_str(&format!(",until-pub-date:{yt}")); }
        }
        if year_from.is_none() && let Some(y) = year_to { url.push_str(&format!("&filter=until-pub-date:{y}")); }
        let json = self.get_json(&url, false, cancel)?;
        let items = json.pointer("/message/items").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(items.iter().map(normalize_crossref_work).filter(|w| !w.title.is_empty()).collect())
    }

    /// 检索语义学术文献。
    fn fetch_s2(&self, query: &str, limit: usize, year_from: Option<i32>, year_to: Option<i32>, cancel: &CancelToken) -> Result<Vec<ResearchWork>, ResearchError> {
        let fields = "paperId,title,year,venue,abstract,citationCount,externalIds,openAccessPdf,url,authors,tldr";
        let mut url = format!("{}/paper/search?query={}&limit={limit}&fields={fields}", self.s2_base, encode_query(query));
        if let (Some(y1), Some(y2)) = (year_from, year_to) { url.push_str(&format!("&year={y1}-{y2}")); }
        else if let Some(y1) = year_from { url.push_str(&format!("&year={y1}-")); }
        else if let Some(y2) = year_to { url.push_str(&format!("&year=-{y2}")); }
        let json = self.get_json(&url, true, cancel)?;
        let data = json.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(data.iter().map(normalize_s2_work).filter(|w| !w.title.is_empty()).collect())
    }

    /// 发起带 User-Agent 与可选 S2 Key 的 GET JSON 请求。
    fn get_json(&self, url: &str, use_s2_key: bool, cancel: &CancelToken) -> Result<Value, ResearchError> {
        let extra: Vec<(&str, &str)> = if use_s2_key && !self.s2_api_key.trim().is_empty() { vec![("x-api-key", self.s2_api_key.as_str())] } else { Vec::new() };
        get_json_with_headers(self.http.as_ref(), url, &self.user_agent, &extra, cancel)
    }
}

/// 解析默认或显式渠道。
fn resolve_sources(query: &str, requested: &[DiscoverySource]) -> Vec<DiscoverySource> {
    if requested.is_empty() {
        return if contains_cjk(query) {
            vec![DiscoverySource::PubScholar, DiscoverySource::Cnki, DiscoverySource::Wanfang, DiscoverySource::Cqvip, DiscoverySource::OpenAlex]
        } else {
            vec![DiscoverySource::OpenAlex, DiscoverySource::Crossref, DiscoverySource::SemanticScholar]
        };
    }
    let mut out = Vec::new();
    for &s in requested { if !out.contains(&s) { out.push(s); } }
    out
}

/// 组装 OpenAlex 年份过滤表达式。
fn build_year_filter(from: Option<i32>, to: Option<i32>) -> Option<String> {
    match (from, to) {
        (Some(a), Some(b)) => Some(format!("publication_year:{a}-{b}")),
        (Some(a), None) => Some(format!("publication_year:>{}", a.saturating_sub(1))),
        (None, Some(b)) => Some(format!("publication_year:<{}", b.saturating_add(1))),
        (None, None) => None,
    }
}
