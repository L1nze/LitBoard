//! search_multi 独立后端：只查询显式选中的国际数据源，并行隔离失败。

#[path = "discovery_multi_dates.rs"]
mod dates;
#[path = "discovery_multi_json.rs"]
mod json_sources;
pub(super) use dates::DateWindow;
use super::{DiscoveryReport, LiveDiscoveryClient, SourceFetchStatus, feeds};
use crate::{ResearchError, discovery::{DiscoverySource, merge_discovery_results}};
use super::coverage::FetchedSource;
use litboard_net::CancelToken;
use serde_json::Value;
use std::time::{Duration, Instant};

const DEFAULT_SOURCES: &str = "arxiv,crossref,pubmed,preprints";
const SOURCE_TIMEOUT: Duration = Duration::from_secs(12);

struct MultiRequest<'a> {
    query: &'a str,
    sources: Vec<DiscoverySource>,
    limit: usize,
    window: Option<DateWindow>,
}

impl LiveDiscoveryClient {
    /// 按 LitMCP search_multi 参数检索，不触发额外查询或入库。
    pub fn search_multi(&self, args: &Value, cancel: &CancelToken) -> Result<DiscoveryReport, ResearchError> {
        let request = MultiRequest::parse(args)?;
        check_cancel(cancel)?;
        let results = std::thread::scope(|scope| {
            let handles = request.sources.iter().map(|&source| {
                let req = &request;
                scope.spawn(move || self.multi_source(source, req, cancel))
            }).collect::<Vec<_>>();
            handles.into_iter().map(|handle| handle.join().unwrap_or_else(|_| Err(invalid("学术源检索线程异常")))).collect::<Vec<_>>()
        });
        check_cancel(cancel)?;
        Ok(self.multi_report(&request, results))
    }

    /// 执行单源限时检索并按真实日期及数量筛选。
    fn multi_source(&self, source: DiscoverySource, req: &MultiRequest<'_>, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        check_cancel(cancel)?;
        let end = Instant::now() + SOURCE_TIMEOUT;
        let client = self.with_deadline(end);
        let mut rows = match source {
            DiscoverySource::Crossref => client.multi_crossref(req, cancel)?,
            DiscoverySource::SemanticScholar => client.multi_s2(req, cancel)?,
            DiscoverySource::Arxiv | DiscoverySource::Pubmed | DiscoverySource::Preprints => client.feeds.fetch_with_window(source, &feeds::FeedRequest {
                query:req.query, limit:req.limit, from:None, to:None, http:client.http.as_ref(), agent:&client.user_agent, cancel,
            }, req.window.as_ref())?,
            _ => return Err(invalid("不支持的数据源")),
        };
        check_cancel(cancel)?;
        if Instant::now() >= end { return Err(invalid("学术源检索超时")); }
        if let Some(window) = &req.window { rows.works.retain(|work| window.contains(&work.pubdate)); }
        rows.works.truncate(req.limit);
        Ok(rows)
    }

    /// 汇总多源成功题录、失败状态并合并重复文献。
    fn multi_report(&self, req: &MultiRequest<'_>, results: Vec<Result<FetchedSource, ResearchError>>) -> DiscoveryReport {
        let mut statuses = Vec::new();
        let mut batches = Vec::new();
        for (&source, result) in req.sources.iter().zip(results) {
            let (count, error, coverage) = match result {
                Ok(fetched) => {
                    let count = fetched.works.len();
                    batches.extend(fetched.works.into_iter().map(|work| (source, work)));
                    (count, None, fetched.coverage)
                }
                Err(error) => (0, Some(self.multi_error(error)), Default::default()),
            };
            statuses.push(SourceFetchStatus { source, count, error, issue:None, browser_url:None, coverage });
        }
        DiscoveryReport { candidates:merge_discovery_results(batches), statuses }
    }

    /// 脱敏并限长多源检索错误信息。
    fn multi_error(&self, error: ResearchError) -> String {
        let mut text = error.to_string();
        if !self.s2_api_key.is_empty() { text = text.replace(&self.s2_api_key,"[redacted]"); }
        text.chars().take(160).collect()
    }
}

impl<'a> MultiRequest<'a> {
    /// 校验多源检索参数并生成请求及日期窗口。
    fn parse(args: &'a Value) -> Result<Self, ResearchError> {
        let object = args.as_object().ok_or_else(|| invalid("检索参数必须为对象"))?;
        if object.keys().any(|key| !["query","sources","limit","days","journal_rank"].contains(&key.as_str())) {
            return Err(invalid("不支持的多源检索参数"));
        }
        let query = args.get("query").and_then(Value::as_str).map(str::trim)
            .filter(|q| !q.is_empty() && q.len() <= 4096)
            .ok_or_else(|| invalid("query 不能为空且最多 4096 字节"))?;
        let source_names = match args.get("sources") {
            None => DEFAULT_SOURCES,
            Some(value) => value.as_str().ok_or_else(|| invalid("sources 必须为逗号分隔字符串"))?,
        };
        let limit = integer(args,"limit",10)?;
        if !(1..=50).contains(&limit) { return Err(invalid("limit 必须在 1 至 50 之间")); }
        let days = integer(args,"days",0)?;
        let rank = args.get("journal_rank");
        if rank.is_some_and(|value| !value.is_null() && !value.is_string()) { return Err(invalid("journal_rank 必须为字符串")); }
        Ok(Self { query, sources:parse_sources(source_names)?, limit:limit as usize, window:DateWindow::recent(days)? })
    }
}

/// 解析逗号分隔的受支持学术源并去重。
fn parse_sources(names: &str) -> Result<Vec<DiscoverySource>, ResearchError> {
    use DiscoverySource::*;
    if names.len() > 1024 { return Err(invalid("sources 过长")); }
    let mut sources = Vec::new();
    for name in names.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        let source = match name.to_ascii_lowercase().as_str() {
            "arxiv" => Arxiv, "crossref" => Crossref, "pubmed" => Pubmed, "preprints" => Preprints,
            "semantic_scholar" | "semanticscholar" => SemanticScholar,
            _ => return Err(invalid("未知数据源；请选择 arxiv,crossref,pubmed,preprints,semantic_scholar")),
        };
        if !sources.contains(&source) { sources.push(source); }
    }
    if sources.is_empty() { return Err(invalid("至少选择一个数据源")); }
    Ok(sources)
}

/// 读取非负整数检索参数或使用默认值。
fn integer(args: &Value, name: &str, default: u64) -> Result<u64, ResearchError> {
    match args.get(name) {
        None => Ok(default), Some(value) => value.as_u64().ok_or_else(|| invalid(format!("{name} 必须为非负整数"))),
    }
}

/// 检查多源检索取消状态并转换错误。
fn check_cancel(cancel: &CancelToken) -> Result<(), ResearchError> { cancel.check().map_err(|error| invalid(error.to_string())) }
/// 构造多源检索输入错误。
fn invalid(message: impl Into<String>) -> ResearchError { ResearchError::InvalidInput(message.into()) }
