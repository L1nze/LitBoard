//! 真实多源学术文献联网发现客户端（OpenAlex / CrossRef / Semantic Scholar / Europe PMC / PubScholar）。

use crate::discovery::{
    DiscoverySource, MergedCandidate, merge_discovery_results, normalize_crossref_work,
    normalize_openalex_work, normalize_s2_work,
};
use crate::error::ResearchError;
use crate::models::{AuthorEntry, EvidenceProviders, ResearchWork};
use crate::normalize::normalize_doi;
use litboard_net::{CancelToken, HttpClient, HttpRequest};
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
    s2_api_key: String,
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
            s2_api_key: std::env::var("S2_API_KEY").unwrap_or_default(),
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

    /// 执行多源学术检索并跨源去重合并（单源报错记录在 `statuses`，不中断其余源）。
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
                    statuses.push(SourceFetchStatus { source: src, count: works.len(), error: None });
                    for w in works {
                        batches.push((src, w));
                    }
                }
                Err(err) => statuses.push(SourceFetchStatus { source: src, count: 0, error: Some(err.to_string()) }),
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
        let oa_url = format!("{}/works/https://doi.org/{}", self.openalex_base, encode_q(&norm));
        if let Ok(json) = self.get_json(&oa_url, false, cancel)
            && json.get("title").and_then(Value::as_str).is_some()
        {
            return Ok(Some(normalize_openalex_work(&json)));
        }
        let cr_url = format!("{}/works/{}", self.crossref_base, encode_q(&norm));
        if let Ok(json) = self.get_json(&cr_url, false, cancel)
            && let Some(msg) = json.get("message")
        {
            return Ok(Some(normalize_crossref_work(msg)));
        }
        Ok(None)
    }

    /// 按来源分发到对应公开学术 API 并解析为标准 `ResearchWork` 列表。
    fn fetch_source(
        &self,
        src: DiscoverySource,
        query: &str,
        limit: usize,
        year_from: Option<i32>,
        year_to: Option<i32>,
        cancel: &CancelToken,
    ) -> Result<Vec<ResearchWork>, ResearchError> {
        match src {
            DiscoverySource::OpenAlex => self.fetch_openalex(query, limit, year_from, year_to, cancel),
            DiscoverySource::Crossref => self.fetch_crossref(query, limit, year_from, year_to, cancel),
            DiscoverySource::SemanticScholar => self.fetch_s2(query, limit, year_from, year_to, cancel),
            DiscoverySource::PubScholar => self.fetch_europe_pmc(query, limit, cancel),
            other => Err(ResearchError::InvalidInput(format!("渠道 {} 暂未配置免登录接口", other.as_str()))),
        }
    }

    /// 检索 OpenAlex `/works`。
    fn fetch_openalex(
        &self,
        query: &str,
        limit: usize,
        year_from: Option<i32>,
        year_to: Option<i32>,
        cancel: &CancelToken,
    ) -> Result<Vec<ResearchWork>, ResearchError> {
        let mut url = format!("{}/works?search={}&per-page={limit}", self.openalex_base, encode_q(query));
        if let Some(f) = build_year_filter(year_from, year_to) {
            url.push_str("&filter=");
            url.push_str(&f);
        }
        let json = self.get_json(&url, false, cancel)?;
        let rows = json.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(rows.iter().map(normalize_openalex_work).filter(|w| !w.title.is_empty()).collect())
    }

    /// 检索 CrossRef `/works`。
    fn fetch_crossref(
        &self,
        query: &str,
        limit: usize,
        year_from: Option<i32>,
        year_to: Option<i32>,
        cancel: &CancelToken,
    ) -> Result<Vec<ResearchWork>, ResearchError> {
        let mut url = format!("{}/works?query={}&rows={limit}", self.crossref_base, encode_q(query));
        if let Some(y) = year_from {
            url.push_str(&format!("&filter=from-pub-date:{y}"));
            if let Some(yt) = year_to {
                url.push_str(&format!(",until-pub-date:{yt}"));
            }
        }
        let json = self.get_json(&url, false, cancel)?;
        let items = json.pointer("/message/items").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(items.iter().map(normalize_crossref_work).filter(|w| !w.title.is_empty()).collect())
    }

    /// 检索 Semantic Scholar `/paper/search`。
    fn fetch_s2(
        &self,
        query: &str,
        limit: usize,
        year_from: Option<i32>,
        year_to: Option<i32>,
        cancel: &CancelToken,
    ) -> Result<Vec<ResearchWork>, ResearchError> {
        let fields = "paperId,title,year,venue,abstract,citationCount,externalIds,openAccessPdf,url,authors,tldr";
        let mut url = format!("{}/paper/search?query={}&limit={limit}&fields={fields}", self.s2_base, encode_q(query));
        if let (Some(y1), Some(y2)) = (year_from, year_to) {
            url.push_str(&format!("&year={y1}-{y2}"));
        } else if let Some(y1) = year_from {
            url.push_str(&format!("&year={y1}-"));
        }
        let json = self.get_json(&url, true, cancel)?;
        let data = json.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(data.iter().map(normalize_s2_work).filter(|w| !w.title.is_empty()).collect())
    }

    /// 检索 Europe PMC 开放医学/预印本接口（零密钥兜底源）。
    fn fetch_europe_pmc(&self, query: &str, limit: usize, cancel: &CancelToken) -> Result<Vec<ResearchWork>, ResearchError> {
        let url = format!("https://www.ebi.ac.uk/europepmc/webservices/rest/search?query={}&format=json&pageSize={limit}", encode_q(query));
        let json = self.get_json(&url, false, cancel)?;
        let list = json.pointer("/resultList/result").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(list.iter().filter_map(normalize_epmc_item).collect())
    }

    /// 发起带 User-Agent 与可选 S2 Key 的 GET JSON 请求。
    fn get_json(&self, url: &str, use_s2_key: bool, cancel: &CancelToken) -> Result<Value, ResearchError> {
        let mut req = HttpRequest::get(url);
        req.headers.insert("User-Agent".into(), self.user_agent.clone());
        req.headers.insert("Accept".into(), "application/json".into());
        if use_s2_key && !self.s2_api_key.trim().is_empty() {
            req.headers.insert("x-api-key".into(), self.s2_api_key.trim().into());
        }
        let resp = self.http.send(&req, cancel).map_err(|e| ResearchError::WebFetchBlocked(e.to_string()))?;
        serde_json::from_slice(&resp.body).map_err(ResearchError::from)
    }
}

/// 默认来源选择（去重保序，缺省使用 OpenAlex + CrossRef + Semantic Scholar）。
fn resolve_sources(_query: &str, requested: &[DiscoverySource]) -> Vec<DiscoverySource> {
    if requested.is_empty() {
        return vec![DiscoverySource::OpenAlex, DiscoverySource::Crossref, DiscoverySource::SemanticScholar];
    }
    let mut out = Vec::new();
    for &s in requested {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// 组装 OpenAlex 年份过滤表达式。
fn build_year_filter(from: Option<i32>, to: Option<i32>) -> Option<String> {
    match (from, to) {
        (Some(a), Some(b)) => Some(format!("publication_year:{a}-{b}")),
        (Some(a), None) => Some(format!("publication_year:>{}", a - 1)),
        (None, Some(b)) => Some(format!("publication_year:<{}", b + 1)),
        (None, None) => None,
    }
}

/// 归一化单条 Europe PMC 结果为 `ResearchWork`。
fn normalize_epmc_item(raw: &Value) -> Option<ResearchWork> {
    let title = raw.get("title").and_then(Value::as_str)?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let doi = normalize_doi(raw.get("doi").and_then(Value::as_str).unwrap_or(""));
    let year = raw.get("pubYear").and_then(Value::as_str).and_then(|s| s.parse::<i32>().ok());
    let authors = raw.get("authorString").and_then(Value::as_str).unwrap_or("")
        .split(',').map(str::trim).filter(|s| !s.is_empty())
        .map(|name| AuthorEntry { name: name.to_string(), orcid: None }).collect();
    Some(ResearchWork {
        doi, title, year, authors,
        source_name: raw.get("journalTitle").and_then(Value::as_str).unwrap_or("").to_string(),
        cited_by: raw.get("citedByCount").and_then(Value::as_i64).unwrap_or(0),
        evidence_providers: EvidenceProviders::default(),
        ..ResearchWork::default()
    })
}

/// 轻量 RFC-3986 查询参数百分比编码。
fn encode_q(raw: &str) -> String {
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
