//! 真实多源学术文献联网发现客户端（OpenAlex / CrossRef / Semantic Scholar / Europe PMC / PubScholar）。

#[path = "discovery_coverage.rs"]
pub(crate) mod coverage;
pub use coverage::SourceCoverage;
#[path = "discovery_feeds.rs"]
mod feeds;
#[path = "discovery_multi.rs"]
mod multi;
#[path = "discovery_abstracts.rs"]
pub mod abstracts;
#[path = "discovery_openalex.rs"]
mod openalex;
#[path = "discovery_budget.rs"]
mod budget;
#[path = "discovery_screen.rs"]
mod screen;
pub use screen::{Screen, Screened, matches_kind};
#[path = "discovery_persist.rs"]
mod persist;
#[path = "discovery_scopus.rs"]
mod scopus;
#[path = "discovery_metadata.rs"]
mod metadata;
#[path = "discovery_live_sources.rs"]
mod live_sources;
#[path = "discovery_pdf_fetch.rs"]
mod pdf_fetch;
pub use pdf_fetch::MAX_CACHED_CHARS;
pub use persist::persist_discovery_report;

use crate::discovery::{DiscoverySource, MergedCandidate, normalize_crossref_work, normalize_openalex_work, merge_discovery_results};
use crate::discovery_cn::{encode_query};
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
    /// 已确认的人工操作或超时状态。
    pub issue: Option<crate::chinese_page::ChineseIssue>,
    /// 遇到验证时供用户手动访问的公开地址。
    pub browser_url: Option<String>,
    /// 上游实际扫描范围；未知量保持空值。
    pub coverage: SourceCoverage,
}

impl SourceFetchStatus {
    /// 区分确认空结果、有限扫描、人工操作及网络故障。
    pub fn outcome(&self) -> &'static str {
        use crate::chinese_page::ChineseIssue;
        match self.issue {
            Some(ChineseIssue::Manual) => "manual_required",
            Some(ChineseIssue::Verification) => "verification_required",
            Some(ChineseIssue::Timeout) => "timeout",
            None if self.error.is_some() => "failed",
            None if self.count > 0 => "ok",
            None if self.coverage.exhausted == Some(true) => "empty",
            None => "scan_limit",
        }
    }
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
    pdf_fetch: Option<pdf_fetch::PdfFetch>,
    semantic_allowed: bool,
    open_access_only: bool,
    rank: crate::quality::RankConfig,
    rank_client: Option<Arc<dyn HttpClient>>,
    pub(crate) document_type: Option<String>,
    openalex_key: String,
    openalex_base: String,
    crossref_base: String,
    s2_base: String,
    feeds: feeds::FeedEndpoints,
    pubscholar_base: String,
    cnki_base: String,
    wanfang_base: String,
    wanfang_key: String,
    cqvip_base: String,
    scopus_base: String,
    scopus_explicit_key: bool,
    s2_api_key: String,
    scopus_api_key: String,
    user_agent: String,
}

impl LiveDiscoveryClient {
    /// 使用官方开放学术端点构造联网发现客户端。
    pub fn new(http: Arc<dyn HttpClient>) -> Self {
        Self {
            http,
            pdf_fetch: None,
            rank: Default::default(), rank_client: None,
            semantic_allowed: false, open_access_only: false, document_type: None, openalex_key: String::new(),
            openalex_base: "https://api.openalex.org".into(),
            crossref_base: "https://api.crossref.org".into(),
            s2_base: "https://api.semanticscholar.org/graph/v1".into(),
            feeds: feeds::FeedEndpoints::default(),
            pubscholar_base: std::env::var("LITBOARD_PUBSCHOLAR_BASE").unwrap_or_else(|_| "https://api.openaire.eu/graph/v4/research-products".into()),
            cnki_base: std::env::var("LITBOARD_CNKI_BASE").unwrap_or_else(|_| "https://kns.cnki.net/kns8s/search".into()),
            cqvip_base: std::env::var("LITBOARD_CQVIP_BASE").unwrap_or_else(|_| "https://qikan.cqvip.com/Qikan/Search/Index".into()),
            wanfang_key: String::new(),
            wanfang_base: std::env::var("LITBOARD_WANFANG_BASE").unwrap_or_else(|_| "https://s.wanfangdata.com.cn/paper".into()),
            scopus_base: std::env::var("LITBOARD_SCOPUS_BASE").unwrap_or_else(|_| "https://api.elsevier.com".into()),
            scopus_explicit_key: false,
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

    /// 指定三路学术 Feed 端点，便于离线测试。
    pub fn with_feed_endpoints(mut self, arxiv: String, pubmed: String, preprints: String) -> Self {
        self.feeds = feeds::FeedEndpoints::new(arxiv, pubmed, preprints);
        self
    }

    /// 覆写中文学术源（PubScholar / CNKI / 万方）Base URL（支持本地回环测试）。
    pub fn with_cn_endpoints(mut self, pubscholar: String, cnki: String, wanfang: String) -> Self {
        self.pubscholar_base = pubscholar.trim_end_matches('/').into();
        self.cnki_base = cnki.trim_end_matches('/').into();
        self.wanfang_base = wanfang.trim_end_matches('/').into();
        self
    }

    /// 注入只读维普题录服务，浏览器站点仍需手动继续。
    pub fn with_cqvip_endpoint(mut self, base: String) -> Self {
        self.cqvip_base=base.trim_end_matches('/').into();
        self
    }

    /// 配置 Scopus Base URL 与配套注入的 API Key，供显式回环测试。
    pub fn with_scopus(mut self, base: String, api_key: String) -> Self {
        self.scopus_base = base.trim_end_matches('/').into();
        self.scopus_api_key = api_key;
        self.scopus_explicit_key = true;
        self
    }

    /// 返回当前已配置的 Elsevier / Scopus API Key（未配置时为空）。
    pub fn scopus_api_key(&self) -> &str {
        &self.scopus_api_key
    }

    /// 仅允许万方官方接口使用用户保存的密钥。
    pub fn with_wanfang_key(mut self, key: String) -> Self {
        self.wanfang_key = key;
        self
    }

    /// 先在上游限定类型，再用标准题录字段核对。
    pub fn with_document_type(mut self, kind: Option<&str>) -> Self {
        self.document_type = kind.filter(|s| !s.is_empty()).map(str::to_owned);
        self
    }

    /// 仅本次请求要求开放获取结果。
    fn with_open_access_filter(mut self, only_open: bool) -> Self {
        self.open_access_only = only_open;
        self
    }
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
