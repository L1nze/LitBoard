//! 调研库初始化、纯 Rust 引文图视图投影、调研计划投影与多模态图片 Base64 编码桥接。

use base64::Engine;
use litboard_agent::{MessageMedia, PlanStepStatus, ResearchPlan};
use litboard_model::WorkspaceSnapshot;
use litboard_research::{
    AuthorEntry, CitationGraph, GraphBuildOptions, ResearchWork, SharedResearchDb, WorkQuery,
    build_citation_graph,
};
use litboard_ui::{
    AgentGraphSummaryView, AgentPlanStepView, AgentPlanView, CitationGraphViewState,
    GraphColorMode, GraphEdgeView, GraphNodeView, compute_graph_layout,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 单张多模态图片最大允许大小（8 MiB，对齐发布版限制）。
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

/// 初始化线程安全调研库句柄（优先配置目录，合成模式用内存）。
pub fn init_research_db(
    config_dir: Option<&Path>,
    library_dir: Option<&Path>,
    ws: &WorkspaceSnapshot,
) -> Option<Arc<SharedResearchDb>> {
    let db = match resolve_research_dir(config_dir, library_dir) {
        Some(dir) => SharedResearchDb::open(&dir).ok()?,
        None => {
            let mem = SharedResearchDb::open_in_memory().ok()?;
            seed_research_works_from_workspace(&mem, ws);
            mem
        }
    };
    Some(Arc::new(db))
}

/// 解析调研库磁盘目录（优先配置目录，回退旧库目录）。
fn resolve_research_dir(config_dir: Option<&Path>, library_dir: Option<&Path>) -> Option<PathBuf> {
    match (config_dir, library_dir) {
        (Some(cfg), Some(lib)) => {
            let cfg_dir = cfg.join("research");
            let lib_dir = lib.join("research");
            if cfg_dir.join("research.db").is_file() {
                Some(cfg_dir)
            } else if lib_dir.join("research.db").is_file() {
                Some(lib_dir)
            } else {
                Some(cfg_dir)
            }
        }
        (Some(cfg), None) => Some(cfg.join("research")),
        (None, Some(lib)) => Some(lib.join("research")),
        (None, None) => None,
    }
}

/// 将工作区前 24 篇活跃文献投影为含 3 个研究簇与跨簇桥接边的 `ResearchWork` 种子。
fn seed_research_works_from_workspace(db: &SharedResearchDb, ws: &WorkspaceSnapshot) {
    let active: Vec<_> = ws.papers.iter().filter(|p| p.deleted_at.is_none()).take(24).collect();
    let mut works = Vec::with_capacity(active.len());
    for (idx, p) in active.iter().enumerate() {
        let cluster = idx % 3;
        let mut refs = Vec::new();
        if idx >= 3 { refs.push(active[idx - 3].id.as_str().to_owned()); }
        if idx >= 6 { refs.push(active[idx - 6].id.as_str().to_owned()); }
        if idx >= 3 && idx % 6 == 0 { refs.push(active[cluster].id.as_str().to_owned()); }
        if idx == 10 || idx == 17 || idx == 22 {
            refs.push(active[(cluster + 1) % 3].id.as_str().to_owned());
            refs.push(active[(cluster + 2) % 3].id.as_str().to_owned());
        }
        works.push(ResearchWork {
            id: p.id.as_str().to_owned(), doi: p.doi.clone(), title: p.title.clone(),
            year: Some(2018 + (idx as i32 % 8)), source_name: p.venue.clone(),
            abstract_text: p.abstract_text.clone(),
            cited_by: ((28 - idx.min(24)) as i64 * 22 + (idx as i64 % 5) * 45),
            authors: p.authors.iter().map(|a| AuthorEntry { name: a.clone(), orcid: None }).collect(),
            refs, ..ResearchWork::default()
        });
    }
    let _ = db.with_db_mut(|d| d.upsert_works(&works));
}

/// 直接基于当前 `SharedResearchDb` 构建引文网络并投影为纯 Rust 三栏视图。
pub fn build_view_from_research_db(db: &SharedResearchDb, title: &str) -> Option<CitationGraphViewState> {
    let all = db.with_db(|d| d.query_works(&WorkQuery { limit: 200, ..Default::default() })).ok()?;
    if all.works.is_empty() {
        return None;
    }
    let by_id: HashMap<String, ResearchWork> = all.works.into_iter().map(|w| (w.id.clone(), w)).collect();
    let mut ranked: Vec<&ResearchWork> = by_id.values().collect();
    ranked.sort_by(|a, b| {
        b.refs.len().cmp(&a.refs.len()).then_with(|| b.cited_by.cmp(&a.cited_by)).then_with(|| a.id.cmp(&b.id))
    });
    let seeds: Vec<String> = ranked.into_iter().take(48).map(|w| w.id.clone()).collect();
    let graph = build_citation_graph(&seeds, &by_id, GraphBuildOptions { depth: 2, max_nodes: 80 });
    let mut view = project_citation_graph(&graph, db, title);
    if seeds.len() > 6 {
        let mut by_cite: Vec<usize> = (0..view.nodes.len()).collect();
        by_cite.sort_by(|&a, &b| view.nodes[b].cited_by.cmp(&view.nodes[a].cited_by));
        let top_seeds: HashSet<usize> = by_cite.into_iter().take(3).collect();
        for (i, n) in view.nodes.iter_mut().enumerate() {
            n.seed = top_seeds.contains(&i);
        }
    }
    Some(view)
}

/// 将 `CitationGraph` 补全作者/期刊/摘要后运行纯 Rust 社区力导向布局，生成 `CitationGraphViewState`。
pub fn project_citation_graph(
    graph: &CitationGraph,
    db: &SharedResearchDb,
    title: &str,
) -> CitationGraphViewState {
    let ids: Vec<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    let details: HashMap<String, ResearchWork> = db
        .with_db(|d| d.get_works(&ids))
        .unwrap_or_default()
        .into_iter()
        .map(|w| (w.id.clone(), w))
        .collect();
    let bridges: HashSet<&str> = graph.meta.key_bridge_nodes.iter().map(String::as_str).collect();
    let mut nodes: Vec<GraphNodeView> = graph.nodes.iter().map(|n| {
        let w = details.get(&n.id);
        let authors = w.map(|x| x.authors.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        let short_label = make_short_label(&authors, n.year, &n.title);
        GraphNodeView {
            id: n.id.clone(), title: n.title.clone(), short_label, authors,
            year: n.year, venue: w.map(|x| x.source_name.clone()).unwrap_or_default(),
            abstract_text: w.map(|x| x.abstract_text.clone()).unwrap_or_default(),
            cited_by: n.cited_by, in_deg: n.in_deg, out_deg: n.out_deg,
            page_rank: n.page_rank, bridge_score: n.bridge_score, community: n.community,
            seed: n.seed, is_bridge: bridges.contains(n.id.as_str()),
            norm_x: 0.5, norm_y: 0.5, radius: 11.0, show_label: n.seed,
        }
    }).collect();
    let mut edges: Vec<GraphEdgeView> = graph.edges.iter()
        .map(|e| GraphEdgeView { from: e.from.clone(), to: e.to.clone(), strength: 0.3 }).collect();
    compute_graph_layout(&mut nodes, &mut edges);
    let selected_node_id = nodes.iter().find(|n| n.seed).or_else(|| nodes.first()).map(|n| n.id.clone());
    CitationGraphViewState {
        open: false,
        title: title.to_owned(),
        community_count: graph.meta.community_count,
        total_nodes: graph.meta.total_nodes,
        hidden_nodes: graph.meta.hidden_nodes,
        nodes, edges, selected_node_id, hovered_node_id: None,
        color_mode: GraphColorMode::ByYear, filter_query: String::new(),
        zoom: 1.0, pan_x: 0.0, pan_y: 0.0,
    }
}

/// 从 `CitationGraph` 提取 AI 侧栏内嵌摘要卡投影。
pub fn project_graph_summary(graph: &CitationGraph) -> AgentGraphSummaryView {
    let bridges: Vec<String> = graph.meta.key_bridge_nodes.iter().take(3).cloned().collect();
    AgentGraphSummaryView {
        node_count: graph.nodes.len(),
        edge_count: graph.edges.len(),
        community_count: graph.meta.community_count,
        key_bridges: bridges,
    }
}

/// 将 `ResearchPlan` 转为 UI 进度条投影。
pub fn project_plan_to_view(plan: &ResearchPlan) -> AgentPlanView {
    AgentPlanView {
        goal: plan.goal.clone(),
        steps: plan.steps.iter().map(|s| AgentPlanStepView {
            id: s.id.clone(),
            content: s.content.clone(),
            status: match s.status {
                PlanStepStatus::Pending => "pending",
                PlanStepStatus::InProgress => "in_progress",
                PlanStepStatus::Completed => "completed",
                PlanStepStatus::Blocked => "blocked",
            }.into(),
            evidence_ids: s.evidence_ids.clone(),
            note: s.note.clone(),
        }).collect(),
    }
}

/// 将本地图片文件编码为 Base64 `MessageMedia`（支持 PNG/JPG/WebP/GIF，上限 8 MiB）。
pub fn encode_image_media(path: &Path) -> Option<MessageMedia> {
    let ext = path.extension().and_then(|e| e.to_str())?.to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    };
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let label = path.file_name().and_then(|n| n.to_str()).unwrap_or("image").to_owned();
    let data_base64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(MessageMedia { mime: mime.into(), data_base64, label })
}

/// 生成类似 `literature-mcp` 的紧凑画布标签（`首位作者, 年份` 或短标题）。
fn make_short_label(authors: &str, year: Option<i32>, title: &str) -> String {
    let first = authors.split([',', ';', '，']).next().unwrap_or("").trim();
    let surname = first.split_whitespace().last().unwrap_or("").trim();
    match (surname.is_empty(), year) {
        (false, Some(y)) => format!("{surname}, {y}"),
        (false, None) => surname.to_string(),
        (true, Some(y)) => format!("{} ({y})", title.chars().take(10).collect::<String>()),
        (true, None) => title.chars().take(12).collect(),
    }
}
