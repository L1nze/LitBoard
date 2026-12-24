//! 有向 Brandes 中介中心度（与画布无向桥分值分别提供）。

use crate::AgentError;
use litboard_net::CancelToken;
use litboard_research::CitationGraph;
use std::collections::{HashMap, VecDeque};

/// 选中集合最多 500 个节点，计算精确归一化有向介数，逐源检查取消。
pub(super) fn centrality(
    graph: &CitationGraph,
    cancel: &CancelToken,
) -> Result<HashMap<String, f64>, AgentError> {
    let n = graph.nodes.len();
    let adj = adjacency(graph);
    let mut scores = vec![0.; n];
    for source in 0..n {
        cancel.check()?;
        accumulate_source(&adj, source, &mut scores);
    }
    let factor = if n > 2 {
        1.0 / ((n - 1) * (n - 2)) as f64
    } else {
        0.0
    };
    Ok(graph
        .nodes
        .iter()
        .zip(scores)
        .map(|(node, score)| (node.id.clone(), score * factor))
        .collect())
}

/// 以稳定节点顺序构造有向邻接表。
fn adjacency(graph: &CitationGraph) -> Vec<Vec<usize>> {
    let indices: HashMap<_, _> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| (node.id.as_str(), i))
        .collect();
    let mut adj = vec![Vec::new(); graph.nodes.len()];
    for edge in &graph.edges {
        adj[indices[edge.from.as_str()]].push(indices[edge.to.as_str()]);
    }
    adj
}

/// 按最短路径依赖从末端回传单源中介度贡献。
fn accumulate_source(adj: &[Vec<usize>], source: usize, scores: &mut [f64]) {
    let (stack, pred, sigma) = shortest_paths(adj, source);
    let mut delta = vec![0.; adj.len()];
    for node in stack.into_iter().rev() {
        for &parent in &pred[node] {
            delta[parent] += (sigma[parent] / sigma[node]) * (1. + delta[node]);
        }
        if node != source {
            scores[node] += delta[node];
        }
    }
}

/// 单源 BFS 计算最短路前驱及条数，边方向为施引→被引。
fn shortest_paths(adj: &[Vec<usize>], source: usize) -> (Vec<usize>, Vec<Vec<usize>>, Vec<f64>) {
    let n = adj.len();
    let mut stack = Vec::with_capacity(n);
    let mut pred = vec![Vec::new(); n];
    let mut sigma = vec![0.; n];
    sigma[source] = 1.;
    let mut distance = vec![usize::MAX; n];
    distance[source] = 0;
    let mut queue = VecDeque::from([source]);
    while let Some(node) = queue.pop_front() {
        stack.push(node);
        for &next in &adj[node] {
            if distance[next] == usize::MAX {
                distance[next] = distance[node] + 1;
                queue.push_back(next);
            }
            if distance[next] == distance[node] + 1 {
                sigma[next] += sigma[node];
                pred[next].push(node);
            }
        }
    }
    (stack, pred, sigma)
}
