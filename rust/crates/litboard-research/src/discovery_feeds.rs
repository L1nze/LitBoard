//! 旧版 arXiv、PubMed、Europe PMC 预印本三路检索。
#[path = "discovery_feed_xml.rs"]
mod xml;
#[path = "discovery_feed_records.rs"]
mod records;

use super::multi::DateWindow;
use super::{SourceCoverage, coverage::{FetchedSource, count}};
use crate::discovery::DiscoverySource;
use crate::discovery_cn::{encode_query, get_json_with_headers};
use crate::error::ResearchError;
use litboard_net::{CancelToken, HttpClient, HttpRequest};
use serde_json::Value;

#[derive(Clone)]
pub(super) struct FeedEndpoints {
    arxiv: String,
    pubmed: String,
    preprints: String,
}

impl Default for FeedEndpoints {
    /// 初始化三种学术检索源官方端点。
    fn default() -> Self {
        Self::new("https://export.arxiv.org/api/query".into(),
            "https://eutils.ncbi.nlm.nih.gov/entrez/eutils".into(),
            "https://www.ebi.ac.uk/europepmc/webservices/rest/search".into())
    }
}

pub(super) struct FeedRequest<'a> {
    pub query: &'a str,
    pub limit: usize,
    pub from: Option<i32>,
    pub to: Option<i32>,
    pub http: &'a dyn HttpClient,
    pub agent: &'a str,
    pub cancel: &'a CancelToken,
}

impl FeedEndpoints {
    /// 官方端点组，也供内存 HTTP 桩使用。
    pub(super) fn new(arxiv: String, pubmed: String, preprints: String) -> Self {
        Self { arxiv, pubmed: pubmed.trim_end_matches('/').to_owned(), preprints }
    }

    /// 单源检索并过滤闭区间年份。
    pub(super) fn fetch(&self, source: DiscoverySource, req: &FeedRequest<'_>) -> Result<FetchedSource, ResearchError> {
        self.fetch_with_window(source, req, None)
    }

    /// 搜索最近日期时使用真实日期窗口；一般检索仍使用原年份范围。
    pub(super) fn fetch_with_window(&self, source: DiscoverySource, req: &FeedRequest<'_>, window: Option<&DateWindow>) -> Result<FetchedSource, ResearchError> {
        let mut rows = match source {
            DiscoverySource::Arxiv => self.arxiv(req, window)?,
            DiscoverySource::Pubmed => self.pubmed(req, window)?,
            DiscoverySource::Preprints => self.preprints(req, window)?,
            _ => return Err(invalid("未知学术数据源")),
        };
        req.cancel.check().map_err(invalid)?;
        rows.works.retain(|work| req.from.is_none_or(|year| work.year.is_some_and(|y| y >= year))
            && req.to.is_none_or(|year| work.year.is_some_and(|y| y <= year))
            && window.is_none_or(|range| range.contains(&work.pubdate)));
        rows.works.truncate(req.limit);
        Ok(rows)
    }

    /// arXiv 官方 Atom 查询。
    fn arxiv(&self, req: &FeedRequest<'_>, window: Option<&DateWindow>) -> Result<FetchedSource, ResearchError> {
        let mut terms = req.query.to_owned();
        if !terms.contains([':', '"']) && !boolean_query(&terms) {
            terms = terms.split_whitespace().map(|word| format!("all:{word}")).collect::<Vec<_>>().join(" AND ");
        }
        if let Some(range) = window {
            terms = format!("({terms}) AND submittedDate:[{}0000 TO {}2359]", range.start.replace('-', ""), range.end.replace('-', ""));
        } else if req.from.is_some() || req.to.is_some() {
            terms = format!("({terms}) AND submittedDate:[{}01010000 TO {}12312359]", req.from.unwrap_or(1000), req.to.unwrap_or(9999));
        }
        let url = format!("{}?search_query={}&start=0&max_results={}&sortBy=relevance&sortOrder=descending", self.arxiv, encode_query(&terms), req.limit);
        let root = fetch_xml(req, &url)?;
        if root.name != "feed" { return Err(invalid("arXiv 缺少 Atom feed")); }
        let total = root.child("totalResults").and_then(|node| node.text().parse().ok());
        let coverage = SourceCoverage::page(root.children("entry").count(), total, None);
        let works = root.children("entry").map(records::arxiv_row).filter_map(Result::transpose).collect::<Result<_,_>>()?;
        Ok(FetchedSource { works, coverage })
    }

    /// PubMed 先取 PMID，再读取结构化摘要。
    fn pubmed_query(&self, req: &FeedRequest<'_>, window: Option<&DateWindow>) -> String {
        let words = req.query.split_whitespace().collect::<Vec<_>>();
        let term = if req.query.contains(['[','"']) || boolean_query(req.query) { req.query.to_owned() }
            else { words.iter().map(|word|format!("{word}[tiab]")).collect::<Vec<_>>().join(" AND ") };
        let mut url = format!("{}/esearch.fcgi?db=pubmed&tool=LitBoard&retmode=json&retmax={}&sort=relevance&term={}",
            self.pubmed, req.limit, encode_query(&term));
        if let Some(range) = window {
            url.push_str(&format!("&datetype=pdat&mindate={}&maxdate={}", range.start.replace('-', "/"), range.end.replace('-', "/")));
        } else if req.from.is_some() || req.to.is_some() {
            url.push_str(&format!("&datetype=pdat&mindate={}/01/01&maxdate={}/12/31", req.from.unwrap_or(1000), req.to.unwrap_or(9999)));
        }
        url
    }

    /// 核对返回的 PMID 顺序和 PubMed 上游计数。
    fn pubmed(&self, req: &FeedRequest<'_>, window: Option<&DateWindow>) -> Result<FetchedSource, ResearchError> {
        let json = fetch_json(req, &self.pubmed_query(req,window))?;
        let ids = pubmed_ids(&json, req.limit)?;
        let total = count(&json["esearchresult"]["count"]);
        if ids.is_empty() { return Ok(FetchedSource { works: Vec::new(), coverage: SourceCoverage::page(0,total,None) }); }
        let url = format!("{}/efetch.fcgi?db=pubmed&tool=LitBoard&retmode=xml&id={}", self.pubmed, ids.join(","));
        let root = fetch_xml(req, &url)?;
        if root.name != "PubmedArticleSet" || root.child("ERROR").is_some() {
            return Err(invalid("PubMed EFetch 未返回文献集"));
        }
        let rows: Vec<_> = root.children("PubmedArticle").chain(root.children("PubmedBookArticle"))
            .filter_map(|record| records::pubmed_row(record,req.from,req.to)).collect();
        let results: Vec<_> = ids.iter().filter_map(|id| rows.iter().find(|work| work.extra_ids.iter().any(|e| e.kind == "pmid" && &e.value == id)).cloned()).collect();
        if results.is_empty() { return Err(invalid("PubMed EFetch 缺少请求的题录")); }
        let coverage = SourceCoverage::page(results.len(), total, None);
        Ok(FetchedSource { works: results, coverage })
    }

    /// Europe PMC 仅检索 PPR 记录。
    fn preprints(&self, req: &FeedRequest<'_>, window: Option<&DateWindow>) -> Result<FetchedSource, ResearchError> {
        let query = if req.query.contains(['"',':','(',')']) || boolean_query(req.query) { req.query.to_owned() }
            else { format!("TITLE_ABS:({})",req.query.split_whitespace().map(|term|format!("\"{term}\"")).collect::<Vec<_>>().join(" AND ")) };
        let mut terms = format!("({query}) AND SRC:PPR");
        if let Some(range) = window {
            terms.push_str(&format!(" AND FIRST_PDATE:[{} TO {}]", range.start, range.end));
        } else if req.from.is_some() || req.to.is_some() {
            terms.push_str(&format!(" AND FIRST_PDATE:[{}-01-01 TO {}-12-31]", req.from.unwrap_or(1000), req.to.unwrap_or(9999)));
        }
        let url = format!("{}?query={}&format=json&resultType=core&pageSize={}", self.preprints, encode_query(&terms), req.limit);
        let json = fetch_json(req, &url)?;
        if json.get("error").is_some() || json.get("errMsg").is_some() {
            return Err(invalid("Europe PMC 返回上游错误"));
        }
        let total = count(&json["hitCount"]);
        let Some(rows) = json.pointer("/resultList/result").and_then(Value::as_array) else {
            return if total == Some(0) { Ok(FetchedSource { works: Vec::new(), coverage: SourceCoverage::page(0,total,None) }) }
                else { Err(invalid("Europe PMC 缺少预印本列表")) };
        };
        let works: Vec<_> = rows.iter().filter_map(records::preprint_row).collect();
        if works.is_empty() && total.is_some_and(|count|count > 0) {
            return Err(invalid("Europe PMC 命中数非零但缺少可识别的预印本题录"));
        }
        Ok(FetchedSource { works, coverage: SourceCoverage::page(rows.len(), total, None) })
    }
}

/// 普通词限定题名/摘要，结构化渠道查询保留原样。
fn boolean_query(query: &str) -> bool {
    query.split_whitespace().any(|s|matches!(s.to_ascii_uppercase().as_str(),"AND"|"OR"|"NOT"|"ANDNOT"))
}

/// 校验 ESearch 返回的 PMID。
fn pubmed_ids(json: &Value, limit: usize) -> Result<Vec<String>, ResearchError> {
    let result = json.get("esearchresult").ok_or_else(|| invalid("PubMed 缺少 ESearch 结果"))?;
    if json.get("error").is_some() || result.get("ERROR").is_some() || result.get("error").is_some() {
        return Err(invalid("PubMed ESearch 返回上游错误"));
    }
    let rows = result.get("idlist").and_then(Value::as_array).ok_or_else(|| invalid("PubMed 缺少 PMID 列表"))?;
    let mut ids = Vec::<String>::new();
    for row in rows.iter().take(limit) {
        let id = row.as_str().filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| invalid("PubMed PMID 无效"))?;
        if !ids.iter().any(|existing| existing == id) { ids.push(id.to_owned()); }
    }
    let count = result.get("count").and_then(|v|v.as_u64().or_else(||v.as_str()?.parse().ok()));
    if ids.is_empty() && count.is_some_and(|n|n>0) { return Err(invalid("PubMed 命中数非零但没有 PMID")); }
    if let Some(errors) = result.get("errorlist").and_then(Value::as_object)
        && errors.iter().any(|(key,value)| value.as_array().is_some_and(|a|!a.is_empty()) && !(key=="phrasesnotfound" && ids.is_empty() && count==Some(0))) {
        return Err(invalid("PubMed ESearch 返回查询错误"));
    }
    Ok(ids)
}

/// 发送官方 JSON 请求。
fn fetch_json(req: &FeedRequest<'_>, url: &str) -> Result<Value, ResearchError> {
    get_json_with_headers(req.http, url, req.agent, &[], req.cancel)
}

/// 限幅读取 XML 响应。
fn fetch_xml(req: &FeedRequest<'_>, url: &str) -> Result<xml::Node, ResearchError> {
    let mut request = HttpRequest::get(url);
    request.headers.insert("User-Agent".into(), req.agent.into());
    request.headers.insert("Accept".into(), "application/xml".into());
    let response = req.http.send(&request, req.cancel).map_err(invalid)?;
    if !(200..300).contains(&response.status) || response.body.len() > 8 * 1024 * 1024 {
        return Err(invalid(format!("学术源 HTTP {} 或正文超限", response.status)));
    }
    let text = std::str::from_utf8(&response.body).map_err(invalid)?;
    xml::parse(text)
}

/// 将学术源错误转换为输入错误。
fn invalid(err: impl ToString) -> ResearchError { ResearchError::InvalidInput(err.to_string()) }
