//! 调研库、全文检索、批注查询与联网学术工具注册中心。

pub use crate::research_tools_schema::research_tool_definitions;

use crate::error::AgentError;
use crate::extra_tools::{WebSearchConfig, register_extra_research_tools};
use crate::research_tools_ops::{
    compact_work_json, exec_backfill_abstracts, exec_build_graph, exec_fetch_page,
    exec_find_literature, exec_graph_neighbors,
};
use crate::session_store::SessionStore;
use crate::tools::ToolRegistry;
use litboard_net::{CancelToken, HttpClient};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{
    CitationGraph, DiscoverySource, LiveDiscoveryClient, SharedResearchDb, WorkQuery,
};
use litboard_search::{FulltextSearchOptions, SharedFulltextStore};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// 跨线程共享的最新构建引文图槽位（供运行时回传 UI 渲染纯 Rust 引文网络）。
pub type SharedGraphSlot = Arc<Mutex<Option<CitationGraph>>>;

/// 注册全部调研类工具所需的依赖上下文。
pub struct ResearchToolDeps {
    /// 主文献库快照。
    pub workspace: Arc<WorkspaceSnapshot>,
    /// 主库全文检索引擎。
    pub fulltext: Option<Arc<SharedFulltextStore>>,
    /// 调研库（`research.db`）。
    pub research_db: Arc<SharedResearchDb>,
    /// 底层安全 HTTP 客户端（供发现与抓网页复用）。
    pub http: Arc<dyn HttpClient>,
    /// 多源学术文献发现客户端。
    pub discovery: LiveDiscoveryClient,
    /// 引文图结果输出槽位。
    pub graph_slot: SharedGraphSlot,
    /// 可选会话磁盘存储（供 PDF 页面截图归档与会话附件渲染）。
    pub session_store: Option<SessionStore>,
    /// TinyFish 学术网页检索显式开关与端点配置。
    pub web_search: WebSearchConfig,
    /// 本轮取消令牌。
    pub cancel: CancelToken,
}

/// 将全部调研、全文、批注、联网发现、PDF 视觉渲染与入库写入工具注册到 `ToolRegistry`。
pub fn register_research_tools(reg: &mut ToolRegistry, deps: ResearchToolDeps) {
    register_library_extra_tools(reg, &deps);
    register_research_db_tools(reg, &deps);
    register_network_tools(reg, &deps);
    register_extra_research_tools(reg, &deps);
    reg.register_write_command("collect_papers", "将调研库候选文献收入正式主库", "library:collect-papers", true);
}

/// 注册跨库全文检索 `fulltext_search` 与批注列表 `list_pdf_annotations`。
fn register_library_extra_tools(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    let ft = deps.fulltext.clone();
    reg.register_read_tool("fulltext_search", "跨主库全文检索", false, false, move |args, _| {
        handle_fulltext_search(ft.as_deref(), args)
    });
    let ws = Arc::clone(&deps.workspace);
    reg.register_read_tool("list_pdf_annotations", "列出 PDF/EPUB 批注", false, false, move |args, _| {
        handle_list_annotations(&ws, args)
    });
}

/// 注册调研库查询、详情、全文窗、语义检索与引文图工具。
fn register_research_db_tools(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    let db1 = Arc::clone(&deps.research_db);
    reg.register_read_tool("search_research", "检索调研库", false, false, move |args, _| handle_search_research(&db1, args));
    let db2 = Arc::clone(&deps.research_db);
    reg.register_read_tool("get_research_work", "获取调研文献详情", false, false, move |args, _| handle_get_work(&db2, args));
    let db3 = Arc::clone(&deps.research_db);
    reg.register_read_tool("read_work_fulltext", "分页读取调研文献全文", false, false, move |args, _| handle_work_fulltext(&db3, args));
    let (db5, gs1) = (Arc::clone(&deps.research_db), Arc::clone(&deps.graph_slot));
    reg.register_read_tool("build_graph", "构建引文网络图", false, false, move |args, _| exec_build_graph(&db5, &gs1, args));
    let gs2 = Arc::clone(&deps.graph_slot);
    reg.register_read_tool("graph_neighbors", "查询引文图邻居", false, false, move |args, _| exec_graph_neighbors(&gs2, args));
}

/// 注册联网文献发现、回填摘要与学术网页抓取工具（标记 `is_network: true`）。
fn register_network_tools(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    let (d1, db1, c1) = (deps.discovery.clone(), Arc::clone(&deps.research_db), deps.cancel.clone());
    reg.register_read_tool("find_literature", "多源学术文献发现", true, false, move |args, _| {
        exec_find_literature(&d1, &db1, args, &[], &c1)
    });
    let (d2, db2, c2) = (deps.discovery.clone(), Arc::clone(&deps.research_db), deps.cancel.clone());
    reg.register_read_tool("search_semanticscholar", "检索 Semantic Scholar", true, false, move |args, _| {
        exec_find_literature(&d2, &db2, args, &[DiscoverySource::SemanticScholar], &c2)
    });
    let (d3, db3, c3) = (deps.discovery.clone(), Arc::clone(&deps.research_db), deps.cancel.clone());
    reg.register_read_tool("search_crossref", "检索 CrossRef", true, false, move |args, _| {
        exec_find_literature(&d3, &db3, args, &[DiscoverySource::Crossref], &c3)
    });
    let (d4, db4, c4) = (deps.discovery.clone(), Arc::clone(&deps.research_db), deps.cancel.clone());
    reg.register_read_tool("backfill_abstracts", "联网回填缺失摘要", true, false, move |args, _| {
        exec_backfill_abstracts(&d4, &db4, args, &c4)
    });
    let (http, c5) = (Arc::clone(&deps.http), deps.cancel.clone());
    reg.register_read_tool("fetch_page", "安全抓取学术网页", true, false, move |args, _| exec_fetch_page(http.as_ref(), args, &c5));
}

/// 执行主库全文检索。
fn handle_fulltext_search(fulltext: Option<&SharedFulltextStore>, args: &Value) -> Result<Value, AgentError> {
    let query = args.get("query").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 query".into()))?;
    let Some(store) = fulltext else { return Ok(json!({ "hits": [], "note": "全文索引未就绪" })) };
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10).clamp(1, 30) as usize;
    let mut res = store.with_store(|s| s.search(query, FulltextSearchOptions::default()))
        .map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
    res.hits.truncate(limit);
    Ok(serde_json::to_value(res).unwrap_or_else(|_| json!({})))
}

/// 列出指定文献或全库的 PDF/EPUB 批注。
fn handle_list_annotations(ws: &WorkspaceSnapshot, args: &Value) -> Result<Value, AgentError> {
    let pid = args.get("paperId").and_then(Value::as_str).map(str::trim).unwrap_or("");
    let q = args.get("query").and_then(Value::as_str).unwrap_or("").trim().to_ascii_lowercase();
    let mut out = Vec::new();
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none() && (pid.is_empty() || p.id.as_str() == pid)) {
        for ann in &p.pdf_annotations {
            if !q.is_empty() && !ann.text.to_ascii_lowercase().contains(&q) && !ann.comment.to_ascii_lowercase().contains(&q) {
                continue;
            }
            out.push(json!({ "paperId": p.id.as_str(), "paperTitle": p.title, "page": ann.position.page_index, "kind": ann.kind, "text": ann.text, "comment": ann.comment }));
            if out.len() >= 40 { break; }
        }
    }
    Ok(json!({ "count": out.len(), "annotations": out }))
}

/// 检索调研库 `research.db`。
fn handle_search_research(db: &SharedResearchDb, args: &Value) -> Result<Value, AgentError> {
    let query = WorkQuery {
        q: args.get("query").and_then(Value::as_str).unwrap_or("").trim().to_string(),
        year_from: args.get("yearFrom").and_then(Value::as_i64).map(|y| y as i32),
        year_to: args.get("yearTo").and_then(Value::as_i64).map(|y| y as i32),
        limit: args.get("limit").and_then(Value::as_u64).unwrap_or(15).clamp(1, 50) as usize,
        ..WorkQuery::default()
    };
    let res = db.with_db(|d| d.query_works(&query)).map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
    let works: Vec<Value> = res.works.iter().map(|w| compact_work_json(w, &[])).collect();
    Ok(json!({ "total": res.total, "totalIsLowerBound": res.total_is_lower_bound, "works": works }))
}

/// 获取调研库单篇文献完整元数据。
fn handle_get_work(db: &SharedResearchDb, args: &Value) -> Result<Value, AgentError> {
    let wid = args.get("workId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 workId".into()))?;
    let mut rows = db.with_db(|d| d.get_works(&[wid.to_string()])).map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
    let work = rows.pop().ok_or_else(|| AgentError::NotFound(format!("调研库中未找到文献：{wid}")))?;
    Ok(serde_json::to_value(work).unwrap_or_else(|_| json!({})))
}

/// 分页读取调研库文献已存全文窗口。
fn handle_work_fulltext(db: &SharedResearchDb, args: &Value) -> Result<Value, AgentError> {
    let wid = args.get("workId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::InvalidInput("缺少必填参数 workId".into()))?;
    let from = args.get("fromChar").and_then(Value::as_u64).unwrap_or(0) as usize;
    let len = args.get("length").and_then(Value::as_u64).unwrap_or(3500) as usize;
    match db.with_db(|d| d.get_fulltext_window(wid, from, len)).map_err(|e| AgentError::PersistenceFailed(e.to_string()))? {
        Some(win) => Ok(serde_json::to_value(win).unwrap_or_else(|_| json!({}))),
        None => Ok(json!({ "workId": wid, "found": false, "message": "该调研文献暂无本地全文" })),
    }
}
