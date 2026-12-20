//! 引文图指标计算：度数统计、PageRank、关键桥节点介数中心性（Brandes）与贪心模块度社区划分。

use crate::graph::GraphEdge;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// 节点入度、出度与无向总度映射。
#[derive(Debug, Clone, Default)]
pub struct DegreeMaps {
    /// 库内被引用次数（入度）。
    pub in_deg: HashMap<String, usize>,
    /// 库内引用次数（出度）。
    pub out_deg: HashMap<String, usize>,
    /// 无向连接度（入度 + 出度）。
    pub degree: HashMap<String, usize>,
}

/// 统计节点入度、出度与无向总度（忽略自环和越界边）。
pub fn degree_maps(ids: &[String], edges: &[GraphEdge]) -> DegreeMaps {
    let mut maps = DegreeMaps::default();
    for id in ids {
        maps.in_deg.insert(id.clone(), 0);
        maps.out_deg.insert(id.clone(), 0);
        maps.degree.insert(id.clone(), 0);
    }
    for e in edges {
        if e.from == e.to || !maps.in_deg.contains_key(&e.from) || !maps.in_deg.contains_key(&e.to) {
            continue;
        }
        *maps.out_deg.entry(e.from.clone()).or_default() += 1;
        *maps.in_deg.entry(e.to.clone()).or_default() += 1;
        *maps.degree.entry(e.from.clone()).or_default() += 1;
        *maps.degree.entry(e.to.clone()).or_default() += 1;
    }
    maps
}

/// 计算引文图 PageRank（阻尼系数 0.85，方向 `from` 引用 `to`，处理悬挂节点）。
pub fn page_rank(ids: &[String], edges: &[GraphEdge], iterations: usize) -> HashMap<String, f64> {
    let n = ids.len();
    if n == 0 {
        return HashMap::new();
    }
    let damping = 0.85_f64;
    let mut ranks: HashMap<String, f64> = ids.iter().map(|id| (id.clone(), 1.0 / n as f64)).collect();
    let mut out_count: HashMap<&str, usize> = ids.iter().map(|id| (id.as_str(), 0)).collect();
    for e in edges {
        if e.from != e.to && out_count.contains_key(e.from.as_str()) && out_count.contains_key(e.to.as_str()) {
            *out_count.entry(e.from.as_str()).or_default() += 1;
        }
    }
    for _ in 0..iterations.max(1) {
        let mut next: HashMap<String, f64> =
            ids.iter().map(|id| (id.clone(), (1.0 - damping) / n as f64)).collect();
        let dangling_sum: f64 = ids
            .iter()
            .filter(|id| out_count.get(id.as_str()).copied().unwrap_or(0) == 0)
            .map(|id| ranks[id])
            .sum();
        let dangling_share = damping * dangling_sum / n as f64;
        for val in next.values_mut() {
            *val += dangling_share;
        }
        for e in edges {
            if let Some(&out) = out_count.get(e.from.as_str())
                && out > 0
                && e.from != e.to
                && next.contains_key(&e.to)
            {
                let add = damping * ranks[&e.from] / out as f64;
                *next.entry(e.to.clone()).or_default() += add;
            }
        }
        ranks = next;
    }
    ranks
}

/// 基于 Brandes 算法计算无向介数中心性，用于识别连接不同研究簇的关键桥节点。
pub fn betweenness_bridges(ids: &[String], edges: &[GraphEdge]) -> HashMap<String, f64> {
    let adj = build_undirected_adj(ids, edges);
    let mut score: HashMap<String, f64> = ids.iter().map(|id| (id.clone(), 0.0)).collect();
    for src in ids {
        accumulate_brandes_source(src, &adj, &mut score);
    }
    for val in score.values_mut() {
        *val /= 2.0;
    }
    score
}

/// Brandes 单源最短路前向 BFS 与反向依赖回传。
fn accumulate_brandes_source(
    src: &str,
    adj: &HashMap<String, Vec<String>>,
    score: &mut HashMap<String, f64>,
) {
    let mut stack = Vec::new();
    let mut pred: HashMap<String, Vec<String>> = HashMap::new();
    let mut sigma: HashMap<String, f64> = HashMap::new();
    let mut dist: HashMap<String, i64> = HashMap::new();
    let mut queue = VecDeque::new();
    sigma.insert(src.to_string(), 1.0);
    dist.insert(src.to_string(), 0);
    queue.push_back(src.to_string());
    while let Some(v) = queue.pop_front() {
        stack.push(v.clone());
        let dv = dist[&v];
        if let Some(nbs) = adj.get(&v) {
            for w in nbs {
                if !dist.contains_key(w) {
                    dist.insert(w.clone(), dv + 1);
                    queue.push_back(w.clone());
                }
                if dist[w] == dv + 1 {
                    *sigma.entry(w.clone()).or_default() += sigma[&v];
                    pred.entry(w.clone()).or_default().push(v.clone());
                }
            }
        }
    }
    let mut delta: HashMap<String, f64> = HashMap::new();
    while let Some(w) = stack.pop() {
        let dw = delta.get(&w).copied().unwrap_or(0.0);
        if let Some(ps) = pred.get(&w) {
            for v in ps {
                let ratio = (sigma[v] / sigma[&w]) * (1.0 + dw);
                *delta.entry(v.clone()).or_default() += ratio;
            }
        }
        if w != src {
            *score.entry(w).or_default() += dw;
        }
    }
}

/// 社区检测：小图走 CNM 贪心模块度合并，按社区规模降序编号（0 = 最大社区）。
pub fn detect_communities(ids: &[String], edges: &[GraphEdge]) -> HashMap<String, usize> {
    if ids.is_empty() {
        return HashMap::new();
    }
    let adj = build_undirected_adj(ids, edges);
    let m2: f64 = adj.values().map(|nbs| nbs.len() as f64).sum();
    let mut groups: Vec<Vec<String>> = if m2 == 0.0 {
        ids.iter().map(|id| vec![id.clone()]).collect()
    } else {
        greedy_modularity_groups(ids, &adj, m2)
    };
    for g in &mut groups {
        g.sort();
    }
    groups.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a[0].cmp(&b[0])));
    let mut out = HashMap::new();
    for (idx, group) in groups.into_iter().enumerate() {
        for id in group {
            out.insert(id, idx);
        }
    }
    out
}

/// CNM 贪心模块度合并：每轮合并 ΔQ 最大且为正的相邻社区对。
fn greedy_modularity_groups(
    ids: &[String],
    adj: &HashMap<String, Vec<String>>,
    m2: f64,
) -> Vec<Vec<String>> {
    let m = m2 / 2.0;
    let mut members: BTreeMap<String, Vec<String>> =
        ids.iter().map(|id| (id.clone(), vec![id.clone()])).collect();
    let mut cdeg: HashMap<String, f64> =
        ids.iter().map(|id| (id.clone(), adj[id].len() as f64)).collect();
    let mut links = build_initial_links(adj);
    for _ in 0..ids.len() {
        let Some((a, b)) = best_merge_pair(&links, &cdeg, m) else { break };
        merge_two_communities(&a, &b, &mut members, &mut cdeg, &mut links);
    }
    members.into_values().collect()
}

/// 初始化无向社区间连边权表。
fn build_initial_links(adj: &HashMap<String, Vec<String>>) -> HashMap<(String, String), f64> {
    let mut links = HashMap::new();
    for (u, nbs) in adj {
        for v in nbs {
            if u < v {
                *links.entry((u.clone(), v.clone())).or_default() += 1.0;
            }
        }
    }
    links
}

/// 查找 ΔQ 最大且严格大于 0 的社区合并对。
fn best_merge_pair(
    links: &HashMap<(String, String), f64>,
    cdeg: &HashMap<String, f64>,
    m: f64,
) -> Option<(String, String)> {
    let mut best: Option<(String, String, f64)> = None;
    for ((a, b), &w) in links {
        let dq = w / m - (cdeg[a] * cdeg[b]) / (2.0 * m * m);
        if dq > 1e-12 && best.as_ref().is_none_or(|cur| dq > cur.2) {
            best = Some((a.clone(), b.clone(), dq));
        }
    }
    best.map(|(a, b, _)| (a, b))
}

/// 将小社区并入大社区并更新社区间边权。
fn merge_two_communities(
    a: &str,
    b: &str,
    members: &mut BTreeMap<String, Vec<String>>,
    cdeg: &mut HashMap<String, f64>,
    links: &mut HashMap<(String, String), f64>,
) {
    let (keep, drop_id) = if members[a].len() >= members[b].len() {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    };
    if let Some(moved) = members.remove(&drop_id) {
        members.get_mut(&keep).expect("keep exists").extend(moved);
    }
    let drop_deg = cdeg.remove(&drop_id).unwrap_or(0.0);
    *cdeg.entry(keep.clone()).or_default() += drop_deg;
    let affected: Vec<((String, String), f64)> = links
        .iter()
        .filter(|((x, y), _)| x == &drop_id || y == &drop_id)
        .map(|(k, &v)| (k.clone(), v))
        .collect();
    for (pair, weight) in affected {
        links.remove(&pair);
        let other = if pair.0 == drop_id { pair.1 } else { pair.0 };
        if other == keep {
            continue;
        }
        let key = if keep < other { (keep.clone(), other) } else { (other, keep.clone()) };
        *links.entry(key).or_default() += weight;
    }
}

/// 构造去重无向邻接表（忽略自环和未知节点）。
fn build_undirected_adj(ids: &[String], edges: &[GraphEdge]) -> HashMap<String, Vec<String>> {
    let present: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut sets: HashMap<String, HashSet<String>> =
        ids.iter().map(|id| (id.clone(), HashSet::new())).collect();
    for e in edges {
        if e.from != e.to && present.contains(e.from.as_str()) && present.contains(e.to.as_str()) {
            sets.get_mut(&e.from).expect("from").insert(e.to.clone());
            sets.get_mut(&e.to).expect("to").insert(e.from.clone());
        }
    }
    sets.into_iter()
        .map(|(k, v)| {
            let mut list: Vec<String> = v.into_iter().collect();
            list.sort();
            (k, list)
        })
        .collect()
}
