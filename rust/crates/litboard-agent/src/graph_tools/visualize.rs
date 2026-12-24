//! 宿主限定的会话图谱 HTML 导出，只有登记成功才返回相对文件路径。

use super::{
    AgentError, CitationGraph, GraphBuildOptions, GraphSelection, SharedGraphSlot,
    SharedResearchDb, ToolExecutionContext, args, graph_summary, make_graph, publish,
    read_selection,
};
use crate::SessionStore;
use serde_json::{Value, json};

const MAX_VISUALIZE_NODES: usize = 120;
const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;
const TEMPLATE: &str = include_str!("citation_graph.html");

/// 构建受审批的选区图、登记附件后发布共享图。
pub(super) fn export(
    db: &SharedResearchDb,
    slot: &SharedGraphSlot,
    store: Option<&SessionStore>,
    raw: &Value,
    ctx: &ToolExecutionContext<'_>,
) -> Result<Value, AgentError> {
    let ids = args::visualize_ids(raw)?;
    let store =
        store.ok_or_else(|| AgentError::InvalidInput("当前会话没有可登记附件的存储".into()))?;
    let selected = read_selection(db, &ids, 0, MAX_VISUALIZE_NODES, ctx.cancel)?;
    let graph = make_graph(
        &selected,
        GraphBuildOptions {
            depth: 0,
            max_nodes: MAX_VISUALIZE_NODES,
        },
        ctx.cancel,
    )?;
    let mut receipt = graph_summary(&selected, &graph);
    if graph.nodes.is_empty() {
        return Ok(receipt);
    }
    let html = render_html(&selected, &graph)?;
    save_html(store, ctx, &html, &mut receipt)?;
    publish(slot, graph);
    Ok(receipt)
}

/// 取消检查后只在当前会话登记单文件附件并填写回执。
fn save_html(
    store: &SessionStore,
    ctx: &ToolExecutionContext<'_>,
    html: &str,
    receipt: &mut Value,
) -> Result<(), AgentError> {
    ctx.cancel.check()?;
    let attachment = store.save_attachment(
        ctx.session_id,
        "citation-graph.html",
        html.as_bytes(),
        "text/html",
        "交互式引文网络图",
    )?;
    receipt["link"] = json!(crate::file_tools::session_links::session_attachment_link(ctx.session_id, &attachment.rel_path));
    receipt["file"] = json!(attachment.rel_path);
    receipt["snapshot"] = json!(attachment.rel_path);
    receipt["attachmentId"] = json!(attachment.id);
    receipt["name"] = json!(attachment.name);
    receipt["bytes"] = json!(attachment.size);
    receipt["offline"] = json!(true);
    Ok(())
}

/// 只构造必要字段。禁止携带外部链接、原始响应、凭据或本地文件路径。
fn render_html(selected: &GraphSelection, graph: &CitationGraph) -> Result<String, AgentError> {
    let nodes:Vec<_>=graph.nodes.iter().map(|node|{
        let work=&selected.works[&node.id];
        let authors:Vec<_>=work.authors.iter().map(|author|author.name.clone()).collect();
        json!({"id":node.id,"title":node.title,"authors":authors,"year":node.year,"source":work.source_name,
            "abstract":work.abstract_text,"citedBy":node.cited_by.max(0),"community":node.community,"inDegree":node.in_deg,
            "outDegree":node.out_deg,"importance":node.importance,"pageRank":node.page_rank,"seed":node.seed})
    }).collect();
    let data = json!({"nodes":nodes,"edges":graph.edges,"total":graph.meta.total_nodes,"hidden":graph.meta.hidden_nodes,
        "missing":selected.missing.len(),"communities":graph.meta.community_count});
    let encoded = serde_json::to_string(&data)?
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let html = TEMPLATE.replacen("__GRAPH_JSON__", &encoded, 1);
    if html.len() > MAX_HTML_BYTES {
        return Err(AgentError::InvalidInput(
            "图谱附件超出大小预算，请缩小选区".into(),
        ));
    }
    Ok(html)
}
