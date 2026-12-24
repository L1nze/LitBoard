//! 所选诱导图的结构分析及有界排名输出。

#[path = "directed.rs"]
mod directed;
use super::{AgentError, CitationGraph, GraphSelection, bounded, graph_summary};
use litboard_net::CancelToken;
use litboard_research::GraphNode;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// 生成选中诱导图的结构化分析回执。
pub(super) fn summarize(
    selected: &GraphSelection,
    graph: &CitationGraph,
    cancel: &CancelToken,
) -> Result<Value, AgentError> {
    let mut result = graph_summary(selected, graph);
    result
        .as_object_mut()
        .expect("graph summary object")
        .remove("topNodes");
    let (components, isolates) = weak_structure(graph);
    let betweenness = directed::centrality(graph, cancel)?;
    result["scope"] = json!("selected");
    result["edgeDirection"] = json!("from 引用 to");
    result["weakComponents"] = json!(components);
    result["isolatedNodes"] = json!(isolates);
    result["rankings"] = json!({
        "pageRank":ranked(graph,selected,|n|n.page_rank),
        "inDegree":ranked(graph,selected,|n|n.in_deg as f64),
        "outDegree":ranked(graph,selected,|n|n.out_deg as f64),
        "betweenness":ranked(graph,selected,|n|betweenness.get(&n.id).copied().unwrap_or_default()),
    });
    let (communities, omitted) = community_summary(graph);
    result["communities"] = json!(communities);
    result["communitiesOmitted"] = json!(omitted);
    result["metricsNote"] = json!(
        "PageRank 与社区复用原生引文图；betweenness 为有向 Brandes 归一化中介中心度；keyBridgeNodes 为画布使用的无向桥节点。"
    );
    Ok(result)
}

/// 同时统计孤立节点及弱连通分量，包含无引用的选中文献。
fn weak_structure(graph: &CitationGraph) -> (usize, usize) {
    let adjacency = weak_adjacency(graph);
    let isolates = adjacency
        .values()
        .filter(|neighbors| neighbors.is_empty())
        .count();
    let mut seen = HashSet::new();
    let mut components = 0;
    for &id in adjacency.keys() {
        if !seen.insert(id) {
            continue;
        }
        components += 1;
        visit_component(&adjacency, &mut seen, id);
    }
    (components, isolates)
}

/// 把有向引用边投影为无向邻接用于连通分量统计。
fn weak_adjacency(graph: &CitationGraph) -> HashMap<&str, Vec<&str>> {
    let mut adjacency: HashMap<&str, Vec<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), Vec::new()))
        .collect();
    for edge in &graph.edges {
        adjacency
            .entry(edge.from.as_str())
            .or_default()
            .push(edge.to.as_str());
        adjacency
            .entry(edge.to.as_str())
            .or_default()
            .push(edge.from.as_str());
    }
    adjacency
}

/// 遍历单个弱连通分量，标记所有成员。
fn visit_component<'a>(
    adjacency: &HashMap<&'a str, Vec<&'a str>>,
    seen: &mut HashSet<&'a str>,
    id: &'a str,
) {
    let mut pending = vec![id];
    while let Some(node) = pending.pop() {
        for &next in &adjacency[node] {
            if seen.insert(next) {
                pending.push(next);
            }
        }
    }
}

/// 按指定图指标排名，保留有界题录摘要。
fn ranked(
    graph: &CitationGraph,
    selected: &GraphSelection,
    score: impl Fn(&GraphNode) -> f64,
) -> Value {
    let mut nodes: Vec<_> = graph.nodes.iter().collect();
    nodes.sort_by(|a, b| score(b).total_cmp(&score(a)).then_with(|| a.id.cmp(&b.id)));
    let requested = nodes.len().min(10);
    let (items,omitted)=bounded(nodes.into_iter().take(10).map(|node|{
        let author=selected.works.get(&node.id).and_then(|w|w.authors.first()).map(|a|a.name.chars().take(45).collect::<String>()).unwrap_or_default();
        json!({"id":node.id,"title":node.title.chars().take(75).collect::<String>(),"year":node.year,"author":author,"citedBy":node.cited_by,"score":(score(node)*100_000.0).round()/100_000.0})
    }),1350);
    json!({"requestedTop":requested,"items":items,"omitted":omitted})
}

/// 汇总社区成员并保留完整成员计数。
fn community_summary(graph: &CitationGraph) -> (Vec<Value>, usize) {
    let mut communities: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for node in &graph.nodes {
        communities
            .entry(node.community)
            .or_default()
            .push(&node.id);
    }
    bounded(
        communities.into_iter().map(|(id, mut members)| {
            members.sort();
            let size = members.len();
            let (members, omitted) = bounded(members.into_iter().map(|id| json!(id)), 400);
            json!({"community":id,"count":size,"members":members,"membersOmitted":omitted})
        }),
        1100,
    )
}
