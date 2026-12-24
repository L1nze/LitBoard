//! 多源检索分派与现有 OpenAlex/Crossref/S2 元数据查询。

use super::{DiscoveryQuery, DiscoveryReport, DiscoverySource, LiveDiscoveryClient, ResearchError, SourceFetchStatus, SourceCoverage, CancelToken, Value, feeds};
use super::coverage::{FetchedSource, count};
use crate::{discovery::{resolve_sources, merge_discovery_results, normalize_crossref_work, normalize_s2_work}, discovery_cn::{encode_query, fetch_chinese_works, browser_search_for}};

impl LiveDiscoveryClient {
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
            match self.fetch_source(src, q, limit, cancel) {
                Ok(fetched) => {
                    statuses.push(SourceFetchStatus { source: src, count: fetched.works.len(), error: None, issue: None, browser_url: None, coverage: fetched.coverage });
                    batches.extend(fetched.works.into_iter().take(limit).map(|work| (src,work)));
                }
                Err(err) => {
                    let browser_url = browser_search_for(src, q, self.document_type.as_deref());
                    let issue = match &err { ResearchError::ChineseSource { kind, .. } => Some(*kind), _ => None };
                    let error = Some(self.redact_discovery_error(err));
                    statuses.push(SourceFetchStatus { source: src, count: 0, error, issue, browser_url, coverage: SourceCoverage::default() });
                }
            }
        }
        cancel.check().map_err(|e| ResearchError::InvalidInput(e.to_string()))?;
        Ok(DiscoveryReport { candidates: merge_discovery_results(batches), statuses })
    }

    /// 不将服务访问密钥放入来源失败回执。
    fn redact_discovery_error(&self, err: ResearchError) -> String {
        let mut error = err.to_string();
        for key in [&self.s2_api_key, &self.openalex_key, &self.wanfang_key, &self.scopus_api_key] {
            if !key.is_empty() { error = error.replace(key, "[redacted]").replace(&encode_query(key), "[redacted]"); }
        }
        error
    }

    /// 只有显式选择 Scopus 才发起授权检索。
    fn fetch_source(&self, src: DiscoverySource, q: &DiscoveryQuery, limit: usize, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        let (query, year_from, year_to) = (q.query.trim(), q.year_from, q.year_to);
        match src {
            DiscoverySource::OpenAlex => self.fetch_openalex(query, limit, year_from, year_to, cancel),
            DiscoverySource::Crossref => self.fetch_crossref(query, limit, year_from, year_to, cancel),
            DiscoverySource::SemanticScholar => self.fetch_s2(query, limit, year_from, year_to, cancel),
            DiscoverySource::Scopus => self.search_scopus_page(query, limit, year_from, year_to, cancel),
            DiscoverySource::Arxiv | DiscoverySource::Pubmed | DiscoverySource::Preprints => self.feeds.fetch(src, &feeds::FeedRequest {
                query, limit, from: year_from, to: year_to, http: self.http.as_ref(), agent: &self.user_agent, cancel,
            }),
            DiscoverySource::PubScholar => self.fetch_chinese(src, &self.pubscholar_base, q, limit, cancel),
            DiscoverySource::Cnki => self.fetch_chinese(src, &self.cnki_base, q, limit, cancel),
            DiscoverySource::Wanfang => self.fetch_chinese(src, &self.wanfang_base, q, limit, cancel),
            DiscoverySource::Cqvip => self.fetch_chinese(src, &self.cqvip_base, q, limit, cancel),
        }
    }

    /// 调用中文题录检索并传递类别与授权设置。
    fn fetch_chinese(&self, src: DiscoverySource, base: &str, query: &DiscoveryQuery, limit: usize, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        fetch_chinese_works(self.http.as_ref(), src, base, &self.user_agent, query, limit, cancel, self.document_type.as_deref(), &self.wanfang_key)
    }

    /// 封装 OpenAlex 关键词及年份检索参数。
    fn fetch_openalex(&self, query: &str, limit: usize, year_from: Option<i32>, year_to: Option<i32>, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        let q = DiscoveryQuery { query: query.into(), sources: Vec::new(), per_source: limit, year_from, year_to };
        self.openalex_results("search", &q, cancel)
    }

    /// 按关键词和年份从 Crossref 检索规范题录。
    fn fetch_crossref(&self, query: &str, limit: usize, year_from: Option<i32>, year_to: Option<i32>, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        let mut url = format!("{}/works?query={}&rows={limit}", self.crossref_base, encode_query(query));
        if let Some(y) = year_from {
            url.push_str(&format!("&filter=from-pub-date:{y}"));
            if let Some(yt) = year_to { url.push_str(&format!(",until-pub-date:{yt}")); }
        }
        if year_from.is_none() && let Some(y) = year_to { url.push_str(&format!("&filter=until-pub-date:{y}")); }
        let json = self.get_json(&url, false, cancel)?;
        let items = json.pointer("/message/items").and_then(Value::as_array)
            .ok_or_else(|| ResearchError::InvalidInput("Crossref 缺少结果列表".into()))?;
        let coverage = SourceCoverage::page(items.len(), count(&json["message"]["total-results"]), None);
        let works = items.iter().map(normalize_crossref_work).filter(|w| !w.title.is_empty()).collect();
        Ok(FetchedSource { works, coverage })
    }

    /// 按关键词和年份检索语义学者题录。
    fn fetch_s2(&self, query: &str, limit: usize, year_from: Option<i32>, year_to: Option<i32>, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        let fields = "paperId,title,year,publicationDate,venue,journal,abstract,citationCount,externalIds,openAccessPdf,url,authors,tldr,publicationTypes";
        let mut url = format!("{}/paper/search?query={}&limit={limit}&fields={fields}", self.s2_base, encode_query(query));
        if let (Some(y1), Some(y2)) = (year_from, year_to) { url.push_str(&format!("&year={y1}-{y2}")); }
        else if let Some(y1) = year_from { url.push_str(&format!("&year={y1}-")); }
        else if let Some(y2) = year_to { url.push_str(&format!("&year=-{y2}")); }
        if self.open_access_only { url.push_str("&openAccessPdf="); }
        let json = self.get_json(&url, true, cancel)?;
        let total = count(&json["total"]);
        let data = match json.get("data").filter(|data| !data.is_null()) {
            Some(Value::Array(data)) => data.as_slice(),
            None if total == Some(0) => &[],
            _ => return Err(ResearchError::InvalidInput("Semantic Scholar 缺少结果列表".into())),
        };
        let coverage = SourceCoverage::page(data.len(), total, count(&json["next"]).map(|_| true));
        let works = data.iter().map(normalize_s2_work).filter(|w| !w.title.is_empty()).collect();
        Ok(FetchedSource { works, coverage })
    }
}
