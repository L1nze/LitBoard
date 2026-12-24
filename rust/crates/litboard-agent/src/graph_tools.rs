//! 宿主注册的调研引文图工具：显式种子分析、直接邻接和审批附件导出。

#[path = "graph_tools/analysis.rs"]
mod analysis;
#[path = "graph_tools/args.rs"]
mod args;
#[path = "graph_tools/expand.rs"]
mod expand;
#[path = "graph_tools/neighbors.rs"]
mod neighbors;
#[path = "graph_tools/schema.rs"]
mod schema;
#[path = "graph_tools/visualize.rs"]
mod visualize;

use super::{ResearchToolDeps, SharedGraphSlot};
use crate::{AgentError, ToolExecutionContext, ToolRegistry, permissions::ToolSecurityPolicy};
use litboard_net::CancelToken;
use litboard_research::{
    CitationGraph, GraphBuildOptions, ResearchError, SharedResearchDb, WorkQuery,
    build_citation_graph, graph_query::GraphSelection,
};
pub(crate) use schema::definitions;
use serde_json::{Value, json};

const OUTPUT_BUDGET: usize = 11_500;

/// 通过真实宿主审批与取消上下文注册，HTML 导出单独授权。
pub(super) fn register(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    let read = ToolSecurityPolicy {
        is_write: false,
        is_network: false,
        is_sensitive: false,
    };
    register_compute_tools(reg, deps, read);
    let db = deps.research_db.clone();
    reg.register_approved_context_tool(
        "graph_neighbors",
        "查询直接引文邻接",
        read,
        move |args, ctx| neighbors::query(&db, args, ctx),
    );
    register_visualize(reg, deps);
    expand::register(reg, deps);
}

/// 注册使用共享图槽的构建和分析入口。
fn register_compute_tools(
    reg: &mut ToolRegistry,
    deps: &ResearchToolDeps,
    read: ToolSecurityPolicy,
) {
    let (db, slot) = (deps.research_db.clone(), deps.graph_slot.clone());
    reg.register_approved_context_tool(
        "build_graph",
        "构建本地引文网络",
        read,
        move |args, ctx| build(&db, &slot, args, ctx),
    );
    let (db, slot) = (deps.research_db.clone(), deps.graph_slot.clone());
    reg.register_approved_context_tool(
        "graph_analyze",
        "分析选中文献的引文诱导图",
        read,
        move |args, ctx| analyze(&db, &slot, args, ctx),
    );
}

/// 注册独立审批的会话图附件导出。
fn register_visualize(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    let (db, slot, store) = (
        deps.research_db.clone(),
        deps.graph_slot.clone(),
        deps.session_store.clone(),
    );
    let write = ToolSecurityPolicy {
        is_write: true,
        is_network: false,
        is_sensitive: true,
    };
    reg.register_approved_context_tool(
        "graph_visualize",
        "审批后生成会话内离线交互引文图",
        write,
        move |args, ctx| visualize::export(&db, &slot, store.as_ref(), args, ctx),
    );
}

/// 兼容原来的 seedIds 和 workIds，未指定时保留确定性的本地前六项。
fn build(
    db: &SharedResearchDb,
    slot: &SharedGraphSlot,
    raw: &Value,
    ctx: &ToolExecutionContext<'_>,
) -> Result<Value, AgentError> {
    let options = args::build_options(raw)?;
    let ids = match args::ids(raw, false)? {
        Some(ids) => ids,
        None => default_seeds(db, ctx.cancel)?,
    };
    if ids.is_empty() {
        return Err(AgentError::NotFound("调研库没有可建图的文献".into()));
    }
    let selected = read_selection(db, &ids, options.depth, options.max_nodes, ctx.cancel)?;
    let graph = make_graph(&selected, options, ctx.cancel)?;
    let result = checked_output(graph_summary(&selected, &graph))?;
    if !graph.nodes.is_empty() {
        publish(slot, graph);
    }
    Ok(result)
}

/// 从本地被引排序前六项生成默认种子。
fn default_seeds(db: &SharedResearchDb, cancel: &CancelToken) -> Result<Vec<String>, AgentError> {
    Ok(db
        .with_db(|d| {
            d.query_works(&WorkQuery {
                limit: 6,
                ..Default::default()
            })
        })
        .map_err(|err| research_error(err, cancel))?
        .works
        .into_iter()
        .map(|w| w.id)
        .collect())
}

/// 分析选中集合的诱导图并更新共享图槽。
fn analyze(
    db: &SharedResearchDb,
    slot: &SharedGraphSlot,
    raw: &Value,
    ctx: &ToolExecutionContext<'_>,
) -> Result<Value, AgentError> {
    args::check_args(raw, &args::ID_FIELDS)?;
    let ids = args::ids(raw, true)?.expect("required IDs");
    let selected = read_selection(db, &ids, 0, 500, ctx.cancel)?;
    let graph = make_graph(
        &selected,
        GraphBuildOptions {
            depth: 0,
            max_nodes: 500,
        },
        ctx.cancel,
    )?;
    let result = checked_output(analysis::summarize(&selected, &graph, ctx.cancel)?)?;
    ctx.cancel.check()?;
    if !graph.nodes.is_empty() {
        publish(slot, graph);
    }
    Ok(result)
}

/// 在取消保护下读取实际选区与扩展题录。
fn read_selection(
    db: &SharedResearchDb,
    ids: &[String],
    depth: usize,
    limit: usize,
    cancel: &CancelToken,
) -> Result<GraphSelection, AgentError> {
    cancel.check()?;
    db.with_db(|db| db.graph_selection(ids, depth, limit, cancel))
        .map_err(|err| research_error(err, cancel))
}

/// 复用原生图算法并补齐未解析种子及截取计数。
fn make_graph(
    selected: &GraphSelection,
    options: GraphBuildOptions,
    cancel: &CancelToken,
) -> Result<CitationGraph, AgentError> {
    cancel.check()?;
    let mut graph = build_citation_graph(&selected.seeds, &selected.works, options);
    cancel.check()?;
    graph.missing_seeds = selected.missing.clone();
    graph.meta.total_nodes += selected.expansion_omitted;
    graph.meta.hidden_nodes += selected.expansion_omitted;
    Ok(graph)
}

/// 将完整图发布至最新共享槽。
fn publish(slot: &SharedGraphSlot, graph: CitationGraph) {
    *slot.lock().unwrap_or_else(|err| err.into_inner()) = Some(graph);
}

/// 保留网络取消优先级并转换调研库错误。
fn research_error(error: ResearchError, cancel: &CancelToken) -> AgentError {
    if cancel.is_cancelled() {
        AgentError::Cancelled
    } else {
        AgentError::PersistenceFailed(error.to_string())
    }
}

/// 检查工具回执的总字符预算。
fn checked_output(value: Value) -> Result<Value, AgentError> {
    if value.to_string().chars().count() > OUTPUT_BUDGET {
        return Err(AgentError::InvalidInput(
            "图谱返回超过输出预算，请缩小所选范围".into(),
        ));
    }
    Ok(value)
}

/// 在每个预算独立裁剪完整 JSON 项，保留精确计数和省略数量。
fn bounded(items: impl IntoIterator<Item = Value>, budget: usize) -> (Vec<Value>, usize) {
    let mut out = Vec::new();
    let mut omitted = 0;
    let mut used = 2;
    for item in items {
        let size = item.to_string().chars().count() + 1;
        if used + size <= budget {
            out.push(item);
            used += size;
        } else {
            omitted += 1;
        }
    }
    (out, omitted)
}

/// 汇总请求身份、规范种子和未命中项目。
fn identity_summary(resolved: &[(String, String)], missing: &[String], seeds: &[String]) -> Value {
    let (missing_ids, missing_omitted) = bounded(missing.iter().map(|id| json!(id)), 1100);
    let (seed_ids, seeds_omitted) = bounded(seeds.iter().map(|id| json!(id)), 1100);
    let aliases = resolved
        .iter()
        .filter(|(raw, id)| raw != id)
        .map(|(raw, id)| json!({"requestedId":raw,"workId":id}));
    let (aliases, aliases_omitted) = bounded(aliases, 850);
    json!({"requestedCount":resolved.len()+missing.len(),"seedCount":seeds.len(),"seeds":seed_ids,
        "seedsOmitted":seeds_omitted,"missing":missing_ids,"missingCount":missing.len(),"missingOmitted":missing_omitted,
        "resolvedAliases":aliases,"resolvedAliasesOmitted":aliases_omitted})
}

/// 汇总原生图指标及按重要性排列的节点。
fn graph_summary(selected: &GraphSelection, graph: &CitationGraph) -> Value {
    let mut result = identity_summary(&selected.resolved, &selected.missing, &selected.seeds);
    let mut ranked: Vec<_> = graph.nodes.iter().collect();
    ranked.sort_by(|a, b| {
        b.importance
            .total_cmp(&a.importance)
            .then_with(|| a.id.cmp(&b.id))
    });
    let (top,_) = bounded(ranked.into_iter().take(10).map(|n|json!({"id":n.id,"title":n.title.chars().take(100).collect::<String>(),"year":n.year,"citedBy":n.cited_by,"community":n.community,"seed":n.seed})),1600);
    let (bridges, _) = bounded(graph.meta.key_bridge_nodes.iter().map(|id| json!(id)), 500);
    result["ok"] = json!(!graph.nodes.is_empty());
    result["nodeCount"] = json!(graph.nodes.len());
    result["edgeCount"] = json!(graph.edges.len());
    if graph.edges.is_empty() && !graph.nodes.is_empty() {
        result["note"] = json!("当前选区无已验证的图内引用，仅包含孤立节点。");
    }
    result["communityCount"] = json!(graph.meta.community_count);
    result["totalNodes"] = json!(graph.meta.total_nodes);
    result["hiddenNodes"] = json!(graph.meta.hidden_nodes);
    result["truncated"] = json!(graph.meta.hidden_nodes > 0);
    result["expansionOmitted"] = json!(selected.expansion_omitted);
    result["depth"] = json!(graph.meta.depth);
    result["keyBridgeNodes"] = json!(bridges);
    result["topNodes"] = json!(top);
    result
}
