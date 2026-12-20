//! 引文图构建器：种子扩展、诱导子图、重要性截取与图指标汇总。

use crate::graph_metrics::{betweenness_bridges, degree_maps, detect_communities, page_rank};
use crate::models::ResearchWork;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// 引文图构建参数。
#[derive(Debug, Clone, Copy)]
pub struct GraphBuildOptions {
    /// 沿引用关系向下扩展的跳数（0..=3，默认 2）。
    pub depth: usize,
    /// 最终保留的最大节点数（10..=500，默认 120）。
    pub max_nodes: usize,
}

impl Default for GraphBuildOptions {
    fn default() -> Self {
        Self { depth: 2, max_nodes: 120 }
    }
}

/// 有向引文边（`from` 引用 `to`）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GraphEdge {
    /// 施引文献 ID。
    pub from: String,
    /// 被引文献 ID。
    pub to: String,
}

/// 引文图节点（附带度数、PageRank、关键桥介数、重要性得分与社区编号）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    /// 文献 ID。
    pub id: String,
    /// 标题。
    pub title: String,
    /// 发表年份。
    pub year: Option<i32>,
    /// 全局被引数。
    pub cited_by: i64,
    /// 是否属于种子集合。
    pub seed: bool,
    /// 图内入度（库内被引）。
    pub in_deg: usize,
    /// 图内出度（库内引用）。
    pub out_deg: usize,
    /// 无向连接度。
    pub degree: usize,
    /// PageRank 分值。
    pub page_rank: f64,
    /// 介数中心性（衡量连接不同研究簇的桥接作用）。
    pub bridge_score: f64,
    /// 可读性截取使用的综合重要性分值。
    pub importance: f64,
    /// 所属引文社区编号（0 表示最大社区）。
    pub community: usize,
}

/// 引文图元信息摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphMeta {
    /// 请求的种子列表。
    pub seeds: Vec<String>,
    /// 实际使用的扩展深度。
    pub depth: usize,
    /// 节点上限。
    pub max_nodes: usize,
    /// 截断前发现的总节点数。
    pub total_nodes: usize,
    /// 截断隐藏的节点数。
    pub hidden_nodes: usize,
    /// 最终保留的边数。
    pub edge_count: usize,
    /// 检测到的社区总数。
    pub community_count: usize,
    /// 按介数中心性排名的关键桥节点 ID 列表（前 5 个）。
    pub key_bridge_nodes: Vec<String>,
}

/// 完整的引文图分析结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CitationGraph {
    /// 最终节点集合。
    pub nodes: Vec<GraphNode>,
    /// 诱导子图有向边集合。
    pub edges: Vec<GraphEdge>,
    /// 不在库中的缺失种子 ID 列表。
    pub missing_seeds: Vec<String>,
    /// 图构建统计与社区元信息。
    pub meta: GraphMeta,
}

/// 基于调研库文献集合构建引文诱导子图并计算度、PageRank、关键桥节点与社区分组。
pub fn build_citation_graph(
    seeds: &[String],
    works_by_id: &HashMap<String, ResearchWork>,
    options: GraphBuildOptions,
) -> CitationGraph {
    let depth = options.depth.min(3);
    let max_nodes = options.max_nodes.clamp(10, 500);
    let seed_ids = unique_non_empty(seeds, 500);
    let seed_set: HashSet<&str> = seed_ids.iter().map(String::as_str).collect();
    let collected = expand_frontier(&seed_ids, works_by_id, depth, max_nodes);
    let missing_seeds: Vec<String> =
        seed_ids.iter().filter(|id| !collected.contains_key(*id)).cloned().collect();
    let all_edges = build_induced_edges(&collected);
    let total_nodes = collected.len();
    let (kept_ids, scores) = select_important_nodes(&collected, &all_edges, max_nodes);
    let kept_set: HashSet<&str> = kept_ids.iter().map(String::as_str).collect();
    let edges: Vec<GraphEdge> = all_edges
        .into_iter()
        .filter(|e| kept_set.contains(e.from.as_str()) && kept_set.contains(e.to.as_str()))
        .collect();
    let deg = degree_maps(&kept_ids, &edges);
    let ranks = page_rank(&kept_ids, &edges, 20);
    let bridges = betweenness_bridges(&kept_ids, &edges);
    let communities = detect_communities(&kept_ids, &edges);
    let nodes = assemble_nodes(&kept_ids, &collected, &seed_set, &deg, &ranks, &bridges, &scores, &communities);
    let community_count = communities.values().copied().collect::<HashSet<_>>().len();
    let key_bridge_nodes = top_bridge_nodes(&bridges, 5);
    CitationGraph {
        meta: GraphMeta {
            seeds: seed_ids, depth, max_nodes, total_nodes,
            hidden_nodes: total_nodes.saturating_sub(nodes.len()),
            edge_count: edges.len(), community_count, key_bridge_nodes,
        },
        nodes, edges, missing_seeds,
    }
}

/// 按 BFS 沿参考文献列表扩展节点集合，优先纳入被当前前沿高频共引的文献。
fn expand_frontier<'a>(
    seed_ids: &[String],
    works_by_id: &'a HashMap<String, ResearchWork>,
    depth: usize,
    max_nodes: usize,
) -> HashMap<String, &'a ResearchWork> {
    let mut collected: HashMap<String, &'a ResearchWork> = HashMap::new();
    let mut frontier = Vec::new();
    for id in seed_ids {
        if let Some(w) = works_by_id.get(id) {
            collected.insert(id.clone(), w);
            frontier.push(id.clone());
        }
    }
    for _ in 0..depth {
        if frontier.is_empty() || collected.len() >= max_nodes {
            break;
        }
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for id in &frontier {
            if let Some(work) = collected.get(id) {
                for r in &work.refs {
                    if !collected.contains_key(r) && works_by_id.contains_key(r) {
                        *counts.entry(r.as_str()).or_default() += 1;
                    }
                }
            }
        }
        let mut candidates: Vec<(&str, usize)> = counts.into_iter().collect();
        candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let budget = max_nodes.saturating_sub(collected.len());
        frontier.clear();
        for (cid, _) in candidates.into_iter().take(budget) {
            if let Some(w) = works_by_id.get(cid) {
                collected.insert(cid.to_string(), w);
                frontier.push(cid.to_string());
            }
        }
    }
    collected
}

/// 构建两端都在当前集合内的诱导子图有向边（去重且去自环）。
fn build_induced_edges(collected: &HashMap<String, &ResearchWork>) -> Vec<GraphEdge> {
    let mut seen = HashSet::new();
    let mut edges = Vec::new();
    for (id, work) in collected {
        for r in &work.refs {
            if r != id && collected.contains_key(r) {
                let edge = GraphEdge { from: id.clone(), to: r.clone() };
                if seen.insert(edge.clone()) {
                    edges.push(edge);
                }
            }
        }
    }
    edges.sort_by(|a, b| a.from.cmp(&b.from).then_with(|| a.to.cmp(&b.to)));
    edges
}

/// 按 `.50 被引 + .25 PageRank + .15 图内入度 + .10 奠基年份` 选取重要节点。
fn select_important_nodes(
    collected: &HashMap<String, &ResearchWork>,
    edges: &[GraphEdge],
    limit: usize,
) -> (Vec<String>, HashMap<String, f64>) {
    let mut ids: Vec<String> = collected.keys().cloned().collect();
    ids.sort();
    let deg = degree_maps(&ids, edges);
    let ranks = page_rank(&ids, edges, 20);
    let years: Vec<i32> = collected.values().filter_map(|w| w.year).collect();
    let newest = years.iter().copied().max().unwrap_or(0);
    let oldest = years.iter().copied().min().unwrap_or(0);
    let cite_raw: HashMap<String, f64> =
        ids.iter().map(|id| (id.clone(), (collected[id].cited_by.max(0) as f64).ln_1p())).collect();
    let in_raw: HashMap<String, f64> =
        ids.iter().map(|id| (id.clone(), (deg.in_deg[id] as f64).ln_1p())).collect();
    let age_raw: HashMap<String, f64> = ids
        .iter()
        .map(|id| (id.clone(), collected[id].year.map(|y| (newest - y) as f64).unwrap_or(0.0)))
        .collect();
    let cite_n = normalize_scores(&cite_raw, 0.0);
    let rank_n = normalize_scores(&ranks, 0.0);
    let in_n = normalize_scores(&in_raw, 0.0);
    let age_n = normalize_scores(&age_raw, if newest == oldest { 0.5 } else { 0.0 });
    let mut scores = HashMap::new();
    for id in &ids {
        let s = 0.50 * cite_n[id] + 0.25 * rank_n[id] + 0.15 * in_n[id] + 0.10 * age_n[id];
        scores.insert(id.clone(), s);
    }
    if ids.len() > limit {
        ids.sort_by(|a, b| {
            scores[b].total_cmp(&scores[a]).then_with(|| cite_raw[b].total_cmp(&cite_raw[a])).then_with(|| a.cmp(b))
        });
        ids.truncate(limit);
    }
    (ids, scores)
}

/// 将分值表线性归一到 `[0.0, 1.0]`。
fn normalize_scores(values: &HashMap<String, f64>, tie: f64) -> HashMap<String, f64> {
    let lo = values.values().copied().fold(f64::INFINITY, f64::min);
    let hi = values.values().copied().fold(f64::NEG_INFINITY, f64::max);
    values
        .iter()
        .map(|(k, &v)| (k.clone(), if (hi - lo).abs() < 1e-12 { tie } else { (v - lo) / (hi - lo) }))
        .collect()
}

/// 组装最终节点列表。
#[allow(clippy::too_many_arguments)]
fn assemble_nodes(
    ids: &[String],
    collected: &HashMap<String, &ResearchWork>,
    seeds: &HashSet<&str>,
    deg: &crate::graph_metrics::DegreeMaps,
    ranks: &HashMap<String, f64>,
    bridges: &HashMap<String, f64>,
    scores: &HashMap<String, f64>,
    communities: &HashMap<String, usize>,
) -> Vec<GraphNode> {
    ids.iter()
        .map(|id| {
            let w = collected[id];
            GraphNode {
                id: id.clone(), title: w.title.clone(), year: w.year, cited_by: w.cited_by,
                seed: seeds.contains(id.as_str()),
                in_deg: deg.in_deg.get(id).copied().unwrap_or(0),
                out_deg: deg.out_deg.get(id).copied().unwrap_or(0),
                degree: deg.degree.get(id).copied().unwrap_or(0),
                page_rank: ranks.get(id).copied().unwrap_or(0.0),
                bridge_score: bridges.get(id).copied().unwrap_or(0.0),
                importance: scores.get(id).copied().unwrap_or(0.0),
                community: communities.get(id).copied().unwrap_or(0),
            }
        })
        .collect()
}

/// 选出介数中心性严格大于 0 的前 K 个关键桥节点。
fn top_bridge_nodes(bridges: &HashMap<String, f64>, k: usize) -> Vec<String> {
    let mut ranked: Vec<(&String, f64)> =
        bridges.iter().filter(|(_, s)| **s > 1e-9).map(|(id, &s)| (id, s)).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    ranked.into_iter().take(k).map(|(id, _)| id.clone()).collect()
}

/// 去重并过滤空字符串。
fn unique_non_empty(list: &[String], cap: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in list {
        let trimmed = item.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
            if out.len() >= cap {
                break;
            }
        }
    }
    out
}
