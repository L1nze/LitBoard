//! 调研工具辅助实现：多源发现、DOI 回填、学术网页抓取与引文图构建/邻居查询。

use crate::error::AgentError;
use litboard_net::CancelToken;
use litboard_research::{
    DiscoveryQuery, DiscoverySource, LiveDiscoveryClient, ResearchWork, SharedResearchDb,
};
#[path = "web_page.rs"]
pub(crate) mod web_page;
use litboard_research::discovery_live::persist_discovery_report;
use serde_json::{Value, json};

#[path = "litmcp_search.rs"]
pub(crate) mod litmcp_search;
#[path = "backfill_abstracts.rs"]
mod backfill;
#[path = "resolve_work.rs"]
mod resolve_work;
#[path = "claim_search.rs"]
pub(crate) mod claim_search;
#[path = "research_work_detail.rs"]
pub(super) mod work_detail;
#[path = "search_coverage.rs"]
mod search_coverage;
pub(crate) use resolve_work::resolve as exec_get_work;
use litboard_protocol::WorkspaceSnapshot;

/// 常规多源发现和明确选择的单源语义检索。
pub(crate) fn exec_search_papers(
    disc: &LiveDiscoveryClient, db: &SharedResearchDb, ws: &WorkspaceSnapshot,
    args: &Value, default_sources: &[DiscoverySource], cancel: &CancelToken,
) -> Result<Value, AgentError> {
    let query = discovery_query(args, default_sources)?;
    let kind = parse_document_type(args)?;
    let disc = disc.clone().with_document_type(kind);
    let mode = args["mode"].as_str().unwrap_or("keyword");
    if !matches!(mode, "keyword" | "semantic") { return Err(AgentError::InvalidInput("只支持 keyword 和 semantic 模式".into())); }
    let screen = screening(args)?;
    let fetched = disc.screened_search(db, &query, &screen, mode == "semantic", cancel);
    cancel.check()?;
    let selected = fetched.map_err(|e| AgentError::UpstreamError(e.to_string()))?;
    save_results(&query.query, selected, db, ws, mode, cancel)
}

/// 统一入库与预算，筛选失败或取消时不提交。
fn save_results(
    query: &str, selected: litboard_research::discovery_live::Screened, db: &SharedResearchDb,
    ws: &WorkspaceSnapshot, mode: &str, cancel: &CancelToken,
) -> Result<Value,AgentError> {
    cancel.check()?;
    let report = persist_discovery_report(db, selected.report).map_err(|err| AgentError::PersistenceFailed(err.to_string()))?;
    let mut output = discovery_result(query, &report, mode);
    if let Some(quality) = selected.quality { output["quality"] = search_coverage::quality(quality); }
    include_works(&mut output, &report, ws);
    let works = output["works"].as_array().expect("works array").clone();
    search_coverage::mark_shown(output["routes"].as_array_mut().expect("routes array"), &works);
    Ok(output)
}

/// 兼容旧助手和 LitMCP 的期刊筛选参数。
pub(crate) fn screening(args: &Value) -> Result<litboard_research::discovery_live::Screen,AgentError> {
    let rank = args.get("journal_rank").or_else(|| args.get("journalRank")).filter(|v| !v.is_null());
    let rule = rank.map(|v| v.as_str().ok_or_else(|| AgentError::InvalidInput("期刊筛选应为文本".into())))
        .transpose()?.unwrap_or("").trim();
    if rule.chars().count() > 200 { return Err(AgentError::InvalidInput("期刊筛选表达式过长".into())); }
    let open_access = match args.get("openAccessOnly").filter(|v| !v.is_null()) {
        None => false,
        Some(value) => value.as_bool().ok_or_else(|| AgentError::InvalidInput("openAccessOnly 必须为布尔值".into()))?,
    };
    Ok(litboard_research::discovery_live::Screen { journal_rank:rule.into(), abstracts:false, open_access })
}

/// 参数错误必须在请求前返回，显式渠道不得静默变成默认源。
fn discovery_query(args: &Value, defaults: &[DiscoverySource]) -> Result<DiscoveryQuery, AgentError> {
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim();
    if query.is_empty() { return Err(AgentError::InvalidInput("缺少必填参数 query".into())); }
    let year_from = if args.get("yearFrom").is_none() { Some(2022) } else { parse_year(args, "yearFrom")? };
    let year_to = parse_year(args, "yearTo")?;
    if matches!((year_from, year_to), (Some(a), Some(b)) if a > b) {
        return Err(AgentError::InvalidInput("起始年份不能晚于截止年份".into()));
    }
    if query.chars().count() > 2000 || args.get("mode").is_some_and(|v| !v.is_string()) {
        return Err(AgentError::InvalidInput("检索词或检索模式不合法".into()));
    }
    Ok(DiscoveryQuery {
        query: query.chars().take(2000).collect(), sources: parse_sources_arg(args.get("sources"), defaults)?,
        per_source: args.get("perSource").or_else(|| args.get("limit")).and_then(Value::as_u64).unwrap_or(20).clamp(1, 25) as usize,
        year_from, year_to,
    })
}

/// 年份参数显式校验。
fn parse_year(args: &Value, key: &str) -> Result<Option<i32>, AgentError> {
    let Some(value) = args.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    if key == "yearFrom" && value.as_i64() == Some(0) { return Ok(None); }
    value.as_i64().filter(|year| (1..=9999).contains(year)).map(|year| Some(year as i32))
        .ok_or_else(|| AgentError::InvalidInput(format!("无效年份：{key}")))
}

/// 文献类别沿用旧版取值。
fn parse_document_type(args: &Value) -> Result<Option<&str>, AgentError> {
    let Some(value) = args.get("documentType").filter(|v| !v.is_null()) else { return Ok(None) };
    value.as_str().filter(|kind| matches!(*kind, "journal" | "master" | "doctoral")).map(Some)
        .ok_or_else(|| AgentError::InvalidInput("文献类型可选 journal、master、doctoral".into()))
}

/// 保留可解析的预算内结果与逐源失败和省略计数。
fn discovery_result(query: &str, report: &litboard_research::DiscoveryReport, mode: &str) -> Value {
    let statuses: Vec<_> = report.statuses.iter().map(|s| json!({
        "source":s.source.as_str(),"count":s.count,"error":s.error.as_deref().map(|e| work_detail::clip(e,80))
    })).collect();
    let query: String = query.chars().filter(|c| !c.is_control()).take(500).collect();
    let ok = report.statuses.iter().any(|s| s.error.is_none());
    let retry: Vec<_> = report.statuses.iter().filter(|s| s.error.is_some()).map(|s| s.source.as_str()).collect();
    json!({"ok":ok,"partial":ok && !retry.is_empty(),"query":query,"count":0,
        "sources":statuses,"works":[],"omitted":report.candidates.len(),"total":report.candidates.len(),
        "mode":mode,"routes":search_coverage::routes(report),"retrySources":retry})
}

/// 逐条放入完整题录，预留质量回执和全文状态的空间。
fn include_works(result: &mut Value, report: &litboard_research::DiscoveryReport, ws: &WorkspaceSnapshot) {
    let mut used = result.to_string().chars().count();
    let ids = resolve_work::LibraryKeys::new(ws);
    let mut selected = std::collections::BTreeMap::new();
    for index in coverage_order(report) {
        let candidate = &report.candidates[index];
        let mut item = compact_work_json(&candidate.work, &candidate.found_in);
        item["inLibrary"] = json!(ids.contains(&candidate.work));
        item["inResearch"] = json!(true);
        let extra = item.to_string().chars().count() + 1;
        if used + extra > 11_100 { continue; }
        used += extra;
        selected.insert(index,item);
    }
    let count = selected.len();
    result["works"] = json!(selected.into_values().collect::<Vec<_>>());
    result["count"] = json!(count);
    result["omitted"] = json!(report.candidates.len() - count);
}

/// 在预算内先为每个来源保留一条独有候选。
fn coverage_order(report: &litboard_research::DiscoveryReport) -> Vec<usize> {
    let mut order = Vec::new();
    for status in &report.statuses {
        if let Some(index) = report.candidates.iter().position(|row| row.found_in.as_slice() == [status.source]) {
            order.push(index);
        }
    }
    let reserved: std::collections::HashSet<_> = order.iter().copied().collect();
    order.extend((0..report.candidates.len()).filter(|index| !reserved.contains(index)));
    order
}

/// 按 DOI 联网回填调研库文献缺失摘要。
pub(crate) fn exec_backfill_abstracts(
    disc: &LiveDiscoveryClient,
    db: &SharedResearchDb,
    args: &Value,
    cancel: &CancelToken,
) -> Result<Value, AgentError> {
    backfill::execute(disc, db, args, cancel)
}

/// 返回有界题录及摘要和片段来源。
pub(crate) fn compact_work_json(w: &ResearchWork, found_in: &[DiscoverySource]) -> Value {
    use work_detail::clip;
    let sources: Vec<&str> = found_in.iter().map(|s| s.as_str()).collect();
    let provider = |name: Option<&str>| name.map(|s| clip(s,80));
    json!({
        "workId":w.id,"title":clip(&w.title,300),"year":w.year,"doi":search_coverage::link(&w.doi),
        "journalRank":clip(&w.rank_badge,120),"issns":w.issns.iter().take(8).map(|s|clip(s,16)).collect::<Vec<_>>(),
        "venue":clip(&w.source_name,160),"type":clip(&w.work_type,80),"citedBy":w.cited_by,
        "oaUrl":search_coverage::link(&w.oa_url),"pageUrl":search_coverage::link(&w.page_url),"foundIn":sources,
        "abstractSnippet":clip(&w.abstract_text,240),"snippet":(!w.snippet.is_empty()).then(||work_detail::snippet(w,320)),
        "evidenceProviders":{"abstractProvider":provider(w.evidence_providers.abstract_provider.as_deref()),
            "snippetProvider":provider(w.evidence_providers.snippet_provider.as_deref())},
    })
}

/// 解析来源字符串数组（支持 OpenAlex / CrossRef / S2 / 中文源 CNKI / 万方 / 维普 / PubScholar）。
fn parse_sources_arg(val: Option<&Value>, fallback: &[DiscoverySource]) -> Result<Vec<DiscoverySource>, AgentError> {
    let Some(value) = val else { return Ok(fallback.to_vec()) };
    let array = value.as_array().filter(|a| !a.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("sources 需为非空来源数组".into()))?;
    let mut parsed = Vec::new();
    for entry in array {
        let source = entry.as_str().and_then(DiscoverySource::from_name)
            .ok_or_else(|| AgentError::InvalidInput(format!("无效学术来源：{entry}")))?;
        if !parsed.contains(&source) { parsed.push(source); }
    }
    Ok(parsed)
}
