//! 调研工具辅助实现：多源发现、DOI 回填、学术网页抓取与引文图构建/邻居查询。

use crate::error::AgentError;
use litboard_net::{CancelToken, HostWhitelist, HttpClient, HttpRequest};
use litboard_research::{
    CitationGraph, DiscoveryQuery, DiscoverySource, GraphBuildOptions, LiveDiscoveryClient,
    ResearchWork, SharedResearchDb, WorkQuery, WorkTextPatch, build_citation_graph,
    webfetch::{check_academic_url, detect_truncation},
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// 执行多源文献联网发现并将结果去重落盘至 `SharedResearchDb`。
pub(crate) fn exec_find_literature(
    disc: &LiveDiscoveryClient,
    db: &SharedResearchDb,
    args: &Value,
    default_sources: &[DiscoverySource],
    cancel: &CancelToken,
) -> Result<Value, AgentError> {
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim();
    if query.is_empty() {
        return Err(AgentError::InvalidInput("缺少必填参数 query".into()));
    }
    let sources = parse_sources_arg(args.get("sources"), default_sources);
    let per_source = args.get("perSource").or_else(|| args.get("limit")).and_then(Value::as_u64).unwrap_or(8).clamp(1, 20) as usize;
    let year_from = args.get("yearFrom").and_then(Value::as_i64).map(|y| y as i32);
    let year_to = args.get("yearTo").and_then(Value::as_i64).map(|y| y as i32);
    let report = disc.search(&DiscoveryQuery { query: query.into(), sources, per_source, year_from, year_to }, cancel)
        .map_err(|e| AgentError::UpstreamError(e.to_string()))?;
    let works: Vec<ResearchWork> = report.candidates.iter().map(|c| c.work.clone()).collect();
    let _ = db.with_db_mut(|d| d.upsert_works(&works));
    let items: Vec<Value> = report.candidates.iter().take(20).map(|c| compact_work_json(&c.work, &c.found_in)).collect();
    let statuses: Vec<Value> = report.statuses.iter().map(|s| json!({ "source": s.source.as_str(), "count": s.count, "error": s.error })).collect();
    Ok(json!({ "query": query, "count": items.len(), "sources": statuses, "works": items }))
}

/// 按 DOI 联网回填调研库文献缺失摘要。
pub(crate) fn exec_backfill_abstracts(
    disc: &LiveDiscoveryClient,
    db: &SharedResearchDb,
    args: &Value,
    cancel: &CancelToken,
) -> Result<Value, AgentError> {
    let ids = string_array(args, "workIds");
    let works = db.with_db(|d| d.get_works(&ids)).map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
    let mut updated = Vec::new();
    for w in works.into_iter().take(10) {
        if w.doi.is_empty() || !w.abstract_text.is_empty() {
            continue;
        }
        if let Ok(Some(fresh)) = disc.lookup_doi(&w.doi, cancel) && !fresh.abstract_text.is_empty() {
            let patch = WorkTextPatch { title: None, abstract_text: Some(fresh.abstract_text) };
            if db.with_db_mut(|d| d.update_work_text(&w.id, &patch, "backfill")).unwrap_or(false) {
                updated.push(w.id);
            }
        }
    }
    Ok(json!({ "updatedCount": updated.len(), "updatedIds": updated }))
}

/// 经公开学术域白名单安全抓取学术网页并剥离 HTML 返回紧凑文本。
pub(crate) fn exec_fetch_page(http: &dyn HttpClient, args: &Value, cancel: &CancelToken) -> Result<Value, AgentError> {
    let raw_url = args.get("url").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 url".into()))?;
    let wl = HostWhitelist::academic_defaults();
    let safe_url = check_academic_url(raw_url, &wl).map_err(|e| AgentError::InvalidInput(e.to_string()))?;
    let mut req = HttpRequest::get(&safe_url);
    req.headers.insert("User-Agent".into(), "LitBoard-Rust/0.2".into());
    let resp = http.send(&req, cancel)?;
    let raw_text = String::from_utf8_lossy(&resp.body);
    let plain = strip_html_tags(&raw_text);
    let cap: String = plain.chars().take(6000).collect();
    let trunc = detect_truncation(&cap, 6000);
    Ok(json!({ "url": safe_url, "status": resp.status, "truncated": trunc.truncated, "text": cap }))
}

/// 从 `ResearchDb` 构建引文网络、写入共享图槽位，并返回图谱摘要 JSON。
pub(crate) fn exec_build_graph(
    db: &SharedResearchDb,
    graph_slot: &Arc<Mutex<Option<CitationGraph>>>,
    args: &Value,
) -> Result<Value, AgentError> {
    let depth = args.get("depth").and_then(Value::as_u64).unwrap_or(2).min(3) as usize;
    let max_nodes = args.get("maxNodes").and_then(Value::as_u64).unwrap_or(80).clamp(10, 300) as usize;
    let all = db.with_db(|d| d.query_works(&WorkQuery { limit: 300, ..WorkQuery::default() }))
        .map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
    let by_id: HashMap<String, ResearchWork> = all.works.into_iter().map(|w| (w.id.clone(), w)).collect();
    let mut seeds = string_array(args, "seedIds");
    if seeds.is_empty() {
        seeds = by_id.values().take(6).map(|w| w.id.clone()).collect();
    }
    let graph = build_citation_graph(&seeds, &by_id, GraphBuildOptions { depth, max_nodes });
    let summary = json!({
        "nodeCount": graph.nodes.len(), "edgeCount": graph.edges.len(),
        "communityCount": graph.meta.community_count, "keyBridgeNodes": graph.meta.key_bridge_nodes,
        "topNodes": graph.nodes.iter().take(10).map(|n| json!({
            "id": n.id, "title": n.title, "year": n.year, "citedBy": n.cited_by, "community": n.community, "seed": n.seed
        })).collect::<Vec<_>>()
    });
    *graph_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(graph);
    Ok(summary)
}

/// 查询当前已构建引文图中指定文献的直接施引/被引邻居。
pub(crate) fn exec_graph_neighbors(graph_slot: &Arc<Mutex<Option<CitationGraph>>>, args: &Value) -> Result<Value, AgentError> {
    let wid = args.get("workId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 workId".into()))?;
    let guard = graph_slot.lock().unwrap_or_else(|e| e.into_inner());
    let Some(g) = guard.as_ref() else {
        return Err(AgentError::NotFound("尚未构建引文图，请先调用 build_graph".into()));
    };
    let citing: Vec<&str> = g.edges.iter().filter(|e| e.to == wid).map(|e| e.from.as_str()).collect();
    let cited: Vec<&str> = g.edges.iter().filter(|e| e.from == wid).map(|e| e.to.as_str()).collect();
    Ok(json!({ "workId": wid, "citedByInGraph": citing, "referencesInGraph": cited }))
}

/// 精简序列化单篇 `ResearchWork` 供模型上下文高效消费。
pub(crate) fn compact_work_json(w: &ResearchWork, found_in: &[DiscoverySource]) -> Value {
    let sources: Vec<&str> = found_in.iter().map(|s| s.as_str()).collect();
    let abs: String = w.abstract_text.chars().take(240).collect();
    json!({
        "workId": w.id, "title": w.title, "year": w.year, "doi": w.doi, "venue": w.source_name,
        "citedBy": w.cited_by, "oaUrl": w.oa_url, "pageUrl": w.page_url,
        "foundIn": sources, "abstractSnippet": abs
    })
}

/// 解析来源字符串数组（支持 OpenAlex / CrossRef / S2 / 中文源 CNKI / 万方 / 维普 / PubScholar）。
fn parse_sources_arg(val: Option<&Value>, fallback: &[DiscoverySource]) -> Vec<DiscoverySource> {
    let Some(arr) = val.and_then(Value::as_array) else { return fallback.to_vec() };
    let parsed: Vec<DiscoverySource> = arr.iter().filter_map(Value::as_str).filter_map(|s| match s.trim().to_ascii_lowercase().as_str() {
        "openalex" => Some(DiscoverySource::OpenAlex),
        "crossref" => Some(DiscoverySource::Crossref),
        "semanticscholar" | "s2" => Some(DiscoverySource::SemanticScholar),
        "pubscholar" | "preprints" => Some(DiscoverySource::PubScholar),
        "cnki" | "知网" => Some(DiscoverySource::Cnki),
        "wanfang" | "万方" => Some(DiscoverySource::Wanfang),
        "cqvip" | "维普" => Some(DiscoverySource::Cqvip),
        _ => None,
    }).collect();
    if parsed.is_empty() { fallback.to_vec() } else { parsed }
}

/// 提取 JSON 字符串数组参数。
fn string_array(args: &Value, key: &str) -> Vec<String> {
    args.get(key).and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// 轻量剥离 HTML 标签并压缩多余空白。
fn strip_html_tags(html: &str) -> String {
    let (mut out, mut in_tag) = (String::with_capacity(html.len().min(8192)), false);
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => { in_tag = false; out.push(' '); }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
