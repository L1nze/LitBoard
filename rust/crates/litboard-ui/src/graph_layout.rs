//! 纯 Rust 引文图几何引擎：社区簇力导向布局、P5–P95 对数半径缩放与局部边强计算（对齐 `literature-mcp`）。

use crate::graph_types::{GraphEdgeView, GraphNodeView};
use std::collections::{HashMap, HashSet};
use std::f32::consts::TAU;

const RADIUS_MIN: f32 = 7.5;
const RADIUS_MAX: f32 = 20.0;
const RADIUS_EASING: f32 = 0.74;

/// 一次性计算节点对数半径、常驻标签标记、边局部引用强度与社区聚簇力导向坐标。
pub fn compute_graph_layout(nodes: &mut [GraphNodeView], edges: &mut [GraphEdgeView]) {
    if nodes.is_empty() {
        return;
    }
    assign_log_radii(nodes);
    mark_prominent_labels(nodes);
    compute_edge_strengths(nodes, edges);
    run_force_layout(nodes, edges);
}

/// 按 P5–P95 截尾对数被引量计算节点视觉半径（对齐 `literature-mcp/layout.py`）。
fn assign_log_radii(nodes: &mut [GraphNodeView]) {
    let mut logs: Vec<f32> = nodes.iter().map(|n| (n.cited_by.max(0) as f32).ln_1p()).collect();
    logs.sort_by(|a, b| a.total_cmp(b));
    let mut lo = percentile(&logs, 0.05);
    let mut hi = percentile(&logs, 0.95);
    if hi <= lo {
        lo = logs[0];
        hi = *logs.last().unwrap_or(&lo);
    }
    for n in nodes.iter_mut() {
        let v = (n.cited_by.max(0) as f32).ln_1p();
        let r = if (hi - lo).abs() < 1e-5 {
            12.0
        } else {
            let t = ((v - lo) / (hi - lo)).clamp(0.0, 1.0).powf(RADIUS_EASING);
            RADIUS_MIN + t * (RADIUS_MAX - RADIUS_MIN)
        };
        n.radius = if n.seed { (r + 2.0).min(RADIUS_MAX + 2.0) } else { r };
    }
}

/// 标记种子节点与高重要度前 `max(12, sqrt(n)*2.5)` 节点常驻显示药丸标签。
fn mark_prominent_labels(nodes: &mut [GraphNodeView]) {
    let limit = (nodes.len() as f32).sqrt().mul_add(2.5, 0.0).ceil().max(12.0) as usize;
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by(|&a, &b| {
        let ka = (nodes[a].seed, nodes[a].is_bridge, nodes[a].in_deg + nodes[a].out_deg, nodes[a].cited_by);
        let kb = (nodes[b].seed, nodes[b].is_bridge, nodes[b].in_deg + nodes[b].out_deg, nodes[b].cited_by);
        kb.cmp(&ka)
    });
    for (rank, idx) in order.into_iter().enumerate() {
        nodes[idx].show_label = nodes[idx].seed || nodes[idx].is_bridge || rank < limit;
    }
}

/// 计算每条边的局部引用强度：`0.55*共同邻居 + 0.30*端点度 + 0.15*同社区`。
fn compute_edge_strengths(nodes: &[GraphNodeView], edges: &mut [GraphEdgeView]) {
    let comm: HashMap<&str, usize> = nodes.iter().map(|n| (n.id.as_str(), n.community)).collect();
    let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
    for e in edges.iter() {
        adj.entry(e.from.clone()).or_default().insert(e.to.clone());
        adj.entry(e.to.clone()).or_default().insert(e.from.clone());
    }
    let raw_deg: Vec<f32> = edges.iter().map(|e| {
        let du = adj.get(&e.from).map_or(1, HashSet::len) as f32;
        let dv = adj.get(&e.to).map_or(1, HashSet::len) as f32;
        (du * dv).sqrt().ln_1p()
    }).collect();
    let lo = raw_deg.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = raw_deg.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    for (idx, e) in edges.iter_mut().enumerate() {
        let nu = adj.get(&e.from);
        let nv = adj.get(&e.to);
        let shared = match (nu, nv) {
            (Some(a), Some(b)) if a.len() > 1 && b.len() > 1 => {
                let inter = a.iter().filter(|x| *x != &e.to && b.contains(*x)).count() as f32;
                inter / (((a.len() - 1) * (b.len() - 1)) as f32).sqrt()
            }
            _ => 0.0,
        };
        let ep = if (hi - lo).abs() < 1e-5 { 0.3 } else { (raw_deg[idx] - lo) / (hi - lo) };
        let same = if comm.get(e.from.as_str()) == comm.get(e.to.as_str()) { 1.0 } else { 0.0 };
        e.strength = (0.55 * shared + 0.30 * ep + 0.15 * same).clamp(0.0, 1.0);
    }
}

/// 社区聚簇初始化 + 64 轮 Fruchterman-Reingold 力导向松弛 + 归一化至 `[0.09, 0.91]`。
fn run_force_layout(nodes: &mut [GraphNodeView], edges: &[GraphEdgeView]) {
    let n = nodes.len();
    if n == 1 {
        nodes[0].norm_x = 0.5;
        nodes[0].norm_y = 0.5;
        return;
    }
    let mut pos = init_community_positions(nodes);
    let idx_map: HashMap<&str, usize> = nodes.iter().enumerate().map(|(i, v)| (v.id.as_str(), i)).collect();
    let pairs: Vec<(usize, usize)> = edges.iter()
        .filter_map(|e| Some((*idx_map.get(e.from.as_str())?, *idx_map.get(e.to.as_str())?)))
        .filter(|(a, b)| a != b).collect();
    let k = (1.0 / (n as f32).sqrt()).max(0.14);
    for iter in 0..64 {
        let temp = 0.16 * (1.0 - iter as f32 / 64.0).max(0.06);
        let disp = compute_forces(nodes, &pos, &pairs, k);
        for i in 0..n {
            let (dx, dy) = disp[i];
            let len = (dx * dx + dy * dy).sqrt().max(1e-4);
            let step = len.min(temp);
            pos[i].0 += dx / len * step;
            pos[i].1 += dy / len * step;
        }
    }
    normalize_positions(nodes, &pos);
}

/// 按社区扇区确定性初始化节点位置（保证每次重开布局稳定且天然分簇）。
fn init_community_positions(nodes: &[GraphNodeView]) -> Vec<(f32, f32)> {
    let mut by_comm: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, n) in nodes.iter().enumerate() {
        by_comm.entry(n.community).or_default().push(i);
    }
    let comm_count = by_comm.len().max(1);
    let mut comms: Vec<usize> = by_comm.keys().copied().collect();
    comms.sort_unstable();
    let mut pos = vec![(0.0f32, 0.0f32); nodes.len()];
    for (ci, cid) in comms.into_iter().enumerate() {
        let sector = TAU * (ci as f32) / (comm_count as f32);
        let cx = if comm_count == 1 { 0.0 } else { 0.42 * sector.cos() };
        let cy = if comm_count == 1 { 0.0 } else { 0.42 * sector.sin() };
        let members = &by_comm[&cid];
        for (mi, &idx) in members.iter().enumerate() {
            let ang = TAU * (mi as f32) / (members.len().max(1) as f32) + sector * 0.5;
            let rad = if nodes[idx].seed { 0.08 } else { 0.14 + 0.18 * ((mi % 3) as f32 / 2.0) };
            pos[idx] = (cx + rad * ang.cos(), cy + rad * ang.sin());
        }
    }
    pos
}

/// 计算单轮排斥力、边引力、同社区凝聚力与微弱向心重力。
fn compute_forces(nodes: &[GraphNodeView], pos: &[(f32, f32)], pairs: &[(usize, usize)], k: f32) -> Vec<(f32, f32)> {
    let n = pos.len();
    let mut disp = vec![(0.0f32, 0.0f32); n];
    for i in 0..n {
        for j in (i + 1)..n {
            let (dx, dy) = (pos[i].0 - pos[j].0, pos[i].1 - pos[j].1);
            let dist = (dx * dx + dy * dy).sqrt().max(0.02);
            let rep = (k * k) / dist * if nodes[i].community == nodes[j].community { 0.72 } else { 1.15 };
            let (fx, fy) = (dx / dist * rep, dy / dist * rep);
            disp[i].0 += fx;
            disp[i].1 += fy;
            disp[j].0 -= fx;
            disp[j].1 -= fy;
        }
        disp[i].0 -= pos[i].0 * 0.04;
        disp[i].1 -= pos[i].1 * 0.04;
    }
    for &(u, v) in pairs {
        let (dx, dy) = (pos[u].0 - pos[v].0, pos[u].1 - pos[v].1);
        let dist = (dx * dx + dy * dy).sqrt().max(0.02);
        let attr = (dist * dist) / k * 0.65;
        let (fx, fy) = (dx / dist * attr, dy / dist * attr);
        disp[u].0 -= fx;
        disp[u].1 -= fy;
        disp[v].0 += fx;
        disp[v].1 += fy;
    }
    disp
}

/// 将松弛后的坐标等比归一化至画布安全边距 `[0.10, 0.90]`。
fn normalize_positions(nodes: &mut [GraphNodeView], pos: &[(f32, f32)]) {
    let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
    for &(x, y) in pos {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let span_x = (max_x - min_x).max(1e-3);
    let span_y = (max_y - min_y).max(1e-3);
    for (n, &(x, y)) in nodes.iter_mut().zip(pos) {
        n.norm_x = 0.10 + ((x - min_x) / span_x) * 0.80;
        n.norm_y = 0.12 + ((y - min_y) / span_y) * 0.76;
    }
}

/// 线性插值求有序浮点数组百分位数。
fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.len() <= 1 {
        return sorted.first().copied().unwrap_or(0.0);
    }
    let idx = (sorted.len() - 1) as f32 * p;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    if lo == hi { sorted[lo] } else { sorted[lo] * (1.0 - (idx - lo as f32)) + sorted[hi] * (idx - lo as f32) }
}
