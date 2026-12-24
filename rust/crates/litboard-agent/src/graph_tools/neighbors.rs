//! 兼容 LitMCP 诱导邻接与旧桌面全库直接邻居，返回有界 JSON。

use super::{
    AgentError, SharedResearchDb, ToolExecutionContext, args, bounded, identity_summary,
    research_error,
};
use litboard_research::graph_query::GraphNeighbors;
use serde_json::{Value, json};

/// 直接读取所选范围或全库邻接并生成回执。
pub(super) fn query(
    db: &SharedResearchDb,
    raw: &Value,
    ctx: &ToolExecutionContext<'_>,
) -> Result<Value, AgentError> {
    let mut allowed = args::ID_FIELDS.to_vec();
    allowed.push("direction");
    args::check_args(raw, &allowed)?;
    let ids = args::ids(raw, true)?.expect("required IDs");
    let direction = args::direction(raw)?;
    let scoped = args::selected_scope(raw);
    let result = db
        .with_db(|db| db.graph_neighbors(&ids, scoped, ctx.cancel))
        .map_err(|err| research_error(err, ctx.cancel))?;
    ctx.cancel.check()?;
    super::checked_output(format_result(&result, &direction, scoped))
}

/// 组装汇总和逐篇有向邻接。
fn format_result(result: &GraphNeighbors, direction: &str, scoped: bool) -> Value {
    let selection = &result.selection;
    let mut out = identity_summary(&selection.resolved, &selection.missing, &selection.seeds);
    out["ok"] = json!(!selection.seeds.is_empty());
    out["scope"] = json!(if scoped { "selected" } else { "library" });
    out["direction"] = json!(direction);
    out["in"] = side(result, &result.incoming, direction != "out", 0, 0, 1300);
    out["out"] = side(
        result,
        &result.outgoing,
        direction != "in",
        result.external_out,
        result.outside_selection,
        1300,
    );
    let (items,omitted)=bounded(result.links.iter().map(|link|{
        json!({"workId":link.work_id,"in":side(result,&link.incoming,direction!="out",0,0,650),
            "out":side(result,&link.outgoing,direction!="in",link.external_out,link.outside_selection,650)})
    }),if !scoped && selection.seeds.len()==1 {2600} else {4100});
    out["neighbors"] = json!(items);
    out["neighborsOmitted"] = json!(omitted);
    if !scoped && selection.seeds.len() == 1 {
        legacy_single(&mut out, result, direction);
    }
    out
}

/// 根据方向和预算返回邻居题录及省略计数。
fn side(
    result: &GraphNeighbors,
    ids: &[String],
    enabled: bool,
    external: usize,
    outside: usize,
    budget: usize,
) -> Value {
    if !enabled {
        return Value::Null;
    }
    let (works,omitted)=bounded(ids.iter().take(30).map(|id|{
        let work=result.selection.works.get(id).or_else(||result.metadata.get(id));
        match work {
            Some(w)=>json!({"workId":id,"title":w.title.chars().take(80).collect::<String>(),"year":w.year,"citedBy":w.cited_by}),
            None=>json!({"workId":id}),
        }
    }),budget);
    json!({"works":works,"count":ids.len(),"omitted":ids.len().saturating_sub(30)+omitted,"externalNotInLibrary":external,"outsideSelection":outside})
}

/// 保留原 Rust workId 调用读取的两项 ID 数组，无需先执行 build_graph。
fn legacy_single(out: &mut Value, result: &GraphNeighbors, direction: &str) {
    out["workId"] = json!(result.selection.seeds[0]);
    let (incoming, in_omitted) = legacy_side(&result.incoming, direction != "out");
    let (outgoing, out_omitted) = legacy_side(&result.outgoing, direction != "in");
    out["citedByInGraph"] = json!(incoming);
    out["referencesInGraph"] = json!(outgoing);
    out["citedByOmitted"] = json!(in_omitted);
    out["referencesOmitted"] = json!(out_omitted);
}

/// 旧回执每方向最多展示三十个 ID，统计预算及数量截取。
fn legacy_side(ids: &[String], enabled: bool) -> (Vec<Value>, usize) {
    let (items, omitted) = bounded(
        ids.iter().take(30).filter(|_| enabled).map(|id| json!(id)),
        700,
    );
    let omitted = if enabled {
        omitted + ids.len().saturating_sub(30)
    } else {
        0
    };
    (items, omitted)
}
