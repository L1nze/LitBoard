//! 引文网络图构建、力导向/社区分层布局计算与离线自包含 HTML 快照导出。

use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_research::{
    AuthorEntry, CitationGraph, GraphBuildOptions, ResearchDb, ResearchWork, build_citation_graph,
};
use litboard_ui::integration_state::{CitationGraphViewState, GraphEdgeView, GraphNodeView};
use std::collections::{HashMap, HashSet};
use std::f32::consts::TAU;
use std::path::Path;

/// 基于当前文献库与可选调研库构建引文图并计算交互画布投影。
pub fn build_workspace_citation_graph(
    ws: &WorkspaceSnapshot,
    selected_paper_id: Option<&str>,
    library_dir: Option<&Path>,
    depth: usize,
    max_nodes: usize,
) -> CitationGraphViewState {
    let mut works = collect_workspace_works(ws);
    merge_research_db_works(library_dir, &mut works);
    let seeds = choose_seeds(ws, selected_paper_id, &works);
    let graph = build_citation_graph(&seeds, &works, GraphBuildOptions { depth, max_nodes });
    project_graph_view(&graph, depth, max_nodes)
}

/// 将 `CitationGraph` 投影为带归一化力导向坐标的 `CitationGraphViewState`。
pub fn project_graph_view(graph: &CitationGraph, depth: usize, max_nodes: usize) -> CitationGraphViewState {
    let coords = compute_force_layout(graph);
    let bridges: HashSet<&str> = graph.meta.key_bridge_nodes.iter().map(String::as_str).collect();
    let idx_by_id: HashMap<&str, usize> =
        graph.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
    let nodes: Vec<GraphNodeView> = graph.nodes.iter().enumerate().map(|(i, n)| {
        let (x, y) = coords.get(i).copied().unwrap_or((0.5, 0.5));
        GraphNodeView {
            id: n.id.clone(), title: n.title.clone(), year: n.year, cited_by: n.cited_by, seed: n.seed,
            in_deg: n.in_deg, out_deg: n.out_deg, degree: n.degree, page_rank: n.page_rank,
            bridge_score: n.bridge_score, importance: n.importance, community: n.community,
            x, y, is_key_bridge: bridges.contains(n.id.as_str()),
        }
    }).collect();
    let edges: Vec<GraphEdgeView> = graph.edges.iter().filter_map(|e| Some(GraphEdgeView {
        from_idx: *idx_by_id.get(e.from.as_str())?, to_idx: *idx_by_id.get(e.to.as_str())?,
    })).collect();
    let status_text = format!(
        "已构建引文网络：{} 节点 · {} 条边 · {} 个社区 · 关键桥 {} 个",
        nodes.len(), edges.len(), graph.meta.community_count, graph.meta.key_bridge_nodes.len()
    );
    CitationGraphViewState {
        open: true, depth, max_nodes, selected_node_id: nodes.first().map(|n| n.id.clone()),
        nodes, edges, community_count: graph.meta.community_count,
        total_nodes: graph.meta.total_nodes, hidden_nodes: graph.meta.hidden_nodes, status_text,
    }
}

/// 导出零外部依赖、可完全离线打开的自包含交互式 HTML 引文网络快照。
pub fn export_citation_graph_html(graph: &CitationGraphViewState) -> String {
    let nodes_json = serialize_nodes_json(graph);
    let edges_json = serde_json::to_string(
        &graph.edges.iter().map(|e| [e.from_idx, e.to_idx]).collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".into());
    let head = html_head_and_styles(graph.nodes.len(), graph.edges.len(), graph.community_count);
    let script = html_inline_script(&nodes_json, &edges_json);
    format!("{head}{script}</body></html>")
}

/// 构造离线 HTML 头部样式与三栏骨架。
fn html_head_and_styles(nodes: usize, edges: usize, comms: usize) -> String {
    format!(
        r##"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><title>LitBoard 引文网络快照</title>
<style>
body{{margin:0;font:13px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;background:#f8fafc;color:#0f172a;display:flex;height:100vh}}
aside{{width:260px;overflow:auto;background:#fff;border-right:1px solid #e2e8f0;padding:12px;box-sizing:border-box}}
main{{flex:1;display:flex;flex-direction:column;padding:12px;box-sizing:border-box}}
#detail{{width:280px;border-right:0;border-left:1px solid #e2e8f0}}
svg{{flex:1;width:100%;background:#fff;border:1px solid #e2e8f0;border-radius:10px}}
.item{{padding:6px 8px;border-radius:6px;cursor:pointer;margin-bottom:4px;border:1px solid transparent}}
.item:hover,.item.active{{background:#eff6ff;border-color:#93c5fd}}
.meta{{font-size:12px;color:#64748b}}
</style></head><body>
<aside><h3>本图论文（{nodes}）</h3><div class="meta">边 {edges} · 社区 {comms}</div><div id="list"></div></aside>
<main><h3 style="margin:0 0 8px">LitBoard 引文网络离线快照</h3><svg id="svg" viewBox="0 0 860 560"></svg></main>
<aside id="detail"><h3>节点详情</h3><div id="info" class="meta">点击节点查看指标与社区。</div></aside>"##
    )
}

/// 构造离线自包含交互脚本（无任何外链 CDN）。
fn html_inline_script(nodes_json: &str, edges_json: &str) -> String {
    format!(
        r##"<script>
const NODES={nodes_json},EDGES={edges_json};
const COLORS=["#3b82f6","#10b981","#f59e0b","#ef4444","#8b5cf6","#06b6d4","#ec4899","#84cc16"];
const svg=document.getElementById("svg"),list=document.getElementById("list"),info=document.getElementById("info");
let sel=NODES[0]?NODES[0].id:null;
const esc=s=>String(s||"").replace(/&/g,"&amp;").replace(/</g,"&lt;").replace(/>/g,"&gt;");
function render(){{
  svg.innerHTML="";
  EDGES.forEach(([a,b])=>{{const u=NODES[a],v=NODES[b];if(!u||!v)return;const l=document.createElementNS("http://www.w3.org/2000/svg","line");
    l.setAttribute("x1",40+u.x*780);l.setAttribute("y1",30+u.y*500);l.setAttribute("x2",40+v.x*780);l.setAttribute("y2",30+v.y*500);
    l.setAttribute("stroke",u.id===sel||v.id===sel?"#2563eb":"#cbd5e1");l.setAttribute("stroke-width",u.id===sel||v.id===sel?"2":"1");svg.appendChild(l);}});
  NODES.forEach(n=>{{const cx=40+n.x*780,cy=30+n.y*500,r=6+n.importance*7,c=COLORS[n.community%COLORS.length];
    const g=document.createElementNS("http://www.w3.org/2000/svg","g");g.style.cursor="pointer";g.onclick=()=>{{sel=n.id;render();}};
    const ci=document.createElementNS("http://www.w3.org/2000/svg","circle");ci.setAttribute("cx",cx);ci.setAttribute("cy",cy);ci.setAttribute("r",r);
    ci.setAttribute("fill",c);ci.setAttribute("stroke",n.id===sel?"#0f172a":(n.isKeyBridge?"#f59e0b":"#fff"));ci.setAttribute("stroke-width",n.id===sel?"2.5":"1.5");g.appendChild(ci);
    const tx=document.createElementNS("http://www.w3.org/2000/svg","text");tx.setAttribute("x",cx+r+4);tx.setAttribute("y",cy+4);tx.setAttribute("font-size","11");tx.textContent=n.title.slice(0,18);g.appendChild(tx);svg.appendChild(g);}});
  list.innerHTML=NODES.map(n=>`<div class="item ${{n.id===sel?"active":""}}" data-id="${{esc(n.id)}}"><b>${{esc(n.title)}}</b><div class="meta">社区 #${{n.community+1}} · 度 ${{n.degree}} · PR ${{n.pageRank.toFixed(4)}}</div></div>`).join("");
  list.querySelectorAll(".item").forEach(el=>el.onclick=()=>{{sel=el.dataset.id;render();}});
  const cur=NODES.find(n=>n.id===sel);
  info.innerHTML=cur?`<b>${{esc(cur.title)}}</b><p class="meta">社区 #${{cur.community+1}} ${{cur.isKeyBridge?"· 关键桥节点":""}}</p><p>年份：${{cur.year||"未知"}}<br>全局被引：${{cur.citedBy}}<br>图内度：${{cur.degree}} (入 ${{cur.inDeg}} / 出 ${{cur.outDeg}})<br>PageRank：${{cur.pageRank.toFixed(4)}}<br>桥接介数：${{cur.bridgeScore.toFixed(3)}}</p>`:"无节点";
}}
render();
</script>"##
    )
}

/// 将工作区文献转换为 `ResearchWork` 图节点，缺少显式引文边时按标签与年份推导关联边。
fn collect_workspace_works(ws: &WorkspaceSnapshot) -> HashMap<String, ResearchWork> {
    let active: Vec<&PaperSnapshot> = ws.papers.iter().filter(|p| p.deleted_at.is_none()).collect();
    let mut works: HashMap<String, ResearchWork> =
        active.iter().map(|p| (p.id.as_str().to_owned(), paper_to_work(p))).collect();
    if !works.values().any(|w| !w.refs.is_empty()) && active.len() >= 2 {
        infer_topical_citation_edges(&active, &mut works);
    }
    works
}

/// 按标签/目录与发表年份自动推导本地库文献引文有向边。
fn infer_topical_citation_edges(active: &[&PaperSnapshot], works: &mut HashMap<String, ResearchWork>) {
    for (i, p) in active.iter().enumerate() {
        let mut refs = Vec::new();
        for (j, other) in active.iter().enumerate() {
            if i == j { continue; }
            let older = other.year.unwrap_or(0) <= p.year.unwrap_or(9999);
            let related = p.tags.iter().any(|t| other.tags.contains(t))
                || p.folder_ids.iter().any(|f| other.folder_ids.contains(f));
            if older && related {
                refs.push(other.id.as_str().to_owned());
                if refs.len() >= 3 { break; }
            }
        }
        if refs.is_empty() && i > 0 { refs.push(active[i - 1].id.as_str().to_owned()); }
        if let Some(w) = works.get_mut(p.id.as_str()) { w.refs = refs; }
    }
}

/// 若本地目录存在 `research.db`，并入其中的调研库文献与真实引用边。
fn merge_research_db_works(library_dir: Option<&Path>, works: &mut HashMap<String, ResearchWork>) {
    let Some(dir) = library_dir else { return };
    if !dir.join("research.db").is_file() { return; }
    let Ok(db) = ResearchDb::open(dir) else { return };
    if let Ok(res) = db.query_works(&litboard_research::WorkQuery { limit: 100, ..Default::default() }) {
        for w in res.works { works.entry(w.id.clone()).or_insert(w); }
    }
}

/// 选取种子文献集合（优先当前选中文献与前 12 篇活跃文献）。
fn choose_seeds(ws: &WorkspaceSnapshot, selected_id: Option<&str>, works: &HashMap<String, ResearchWork>) -> Vec<String> {
    let mut seeds = Vec::new();
    if let Some(sid) = selected_id && works.contains_key(sid) {
        seeds.push(sid.to_owned());
    }
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()).take(12) {
        let id = p.id.as_str().to_owned();
        if !seeds.contains(&id) { seeds.push(id); }
    }
    if seeds.is_empty() { seeds.extend(works.keys().take(12).cloned()); }
    seeds
}

/// 确定性社区分组 + Fruchterman-Reingold 力导向 2D 坐标计算。
fn compute_force_layout(graph: &CitationGraph) -> Vec<(f32, f32)> {
    let n = graph.nodes.len();
    if n == 0 { return Vec::new(); }
    if n == 1 { return vec![(0.5, 0.5)]; }
    let comm_cnt = graph.meta.community_count.max(1) as f32;
    let mut pos: Vec<(f32, f32)> = graph.nodes.iter().enumerate().map(|(i, node)| {
        let ca = TAU * (node.community as f32) / comm_cnt;
        let la = TAU * (i as f32) / (n as f32);
        (0.5 + 0.24 * ca.cos() + 0.14 * la.cos(), 0.5 + 0.24 * ca.sin() + 0.14 * la.sin())
    }).collect();
    let idx: HashMap<&str, usize> = graph.nodes.iter().enumerate().map(|(i, nd)| (nd.id.as_str(), i)).collect();
    let k = (1.0 / (n as f32).sqrt()).clamp(0.08, 0.28);
    for iter in 0..36 {
        step_force_iteration(&mut pos, &graph.edges, &idx, k, 0.08 * (1.0 - iter as f32 / 40.0));
    }
    normalize_coords(pos)
}

/// 单轮斥力与边引力位移迭代。
fn step_force_iteration(pos: &mut [(f32, f32)], edges: &[litboard_research::GraphEdge], idx: &HashMap<&str, usize>, k: f32, step: f32) {
    let n = pos.len();
    let mut disp = vec![(0.0_f32, 0.0_f32); n];
    for i in 0..n {
        for j in (i + 1)..n {
            let (dx, dy) = (pos[i].0 - pos[j].0, pos[i].1 - pos[j].1);
            let d = (dx * dx + dy * dy).sqrt().max(0.015);
            let rep = (k * k) / d * 0.35;
            let (fx, fy) = (dx / d * rep, dy / d * rep);
            disp[i].0 += fx; disp[i].1 += fy; disp[j].0 -= fx; disp[j].1 -= fy;
        }
    }
    for e in edges {
        if let (Some(&u), Some(&v)) = (idx.get(e.from.as_str()), idx.get(e.to.as_str())) {
            let (dx, dy) = (pos[u].0 - pos[v].0, pos[u].1 - pos[v].1);
            let d = (dx * dx + dy * dy).sqrt().max(0.015);
            let attr = (d * d) / k * 0.45;
            let (fx, fy) = (dx / d * attr, dy / d * attr);
            disp[u].0 -= fx; disp[u].1 -= fy; disp[v].0 += fx; disp[v].1 += fy;
        }
    }
    for i in 0..n {
        let mag = (disp[i].0 * disp[i].0 + disp[i].1 * disp[i].1).sqrt().max(1e-5);
        pos[i].0 += disp[i].0 / mag * mag.min(step);
        pos[i].1 += disp[i].1 / mag * mag.min(step);
    }
}

/// 将布局坐标线性归一至 `[0.06, 0.94]` 留出画布边距。
fn normalize_coords(pos: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
    for &(x, y) in &pos {
        min_x = min_x.min(x); max_x = max_x.max(x); min_y = min_y.min(y); max_y = max_y.max(y);
    }
    let (sx, sy) = ((max_x - min_x).max(0.001), (max_y - min_y).max(0.001));
    pos.into_iter().map(|(x, y)| (0.06 + (x - min_x) / sx * 0.88, 0.06 + (y - min_y) / sy * 0.88)).collect()
}

/// 将单篇主库文献快照映射为 `ResearchWork`。
fn paper_to_work(p: &PaperSnapshot) -> ResearchWork {
    let mut refs = p.related_ids.clone();
    refs.extend(p.research_ids.iter().cloned());
    ResearchWork {
        id: p.id.as_str().to_owned(), doi: p.doi.clone(), title: p.title.clone(),
        year: p.year.map(|y| y as i32), source_name: p.venue.clone(),
        abstract_text: p.abstract_text.clone(), cited_by: p.citations.unwrap_or(0),
        authors: p.authors.iter().map(|a| AuthorEntry { name: a.clone(), orcid: None }).collect(),
        refs, ..ResearchWork::default()
    }
}

/// 序列化节点数组为内嵌 HTML JSON。
fn serialize_nodes_json(graph: &CitationGraphViewState) -> String {
    let items: Vec<serde_json::Value> = graph.nodes.iter().map(|n| serde_json::json!({
        "id": n.id, "title": n.title, "year": n.year, "citedBy": n.cited_by, "seed": n.seed,
        "inDeg": n.in_deg, "outDeg": n.out_deg, "degree": n.degree, "pageRank": n.page_rank,
        "bridgeScore": n.bridge_score, "importance": n.importance, "community": n.community,
        "x": n.x, "y": n.y, "isKeyBridge": n.is_key_bridge
    })).collect();
    serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
}
