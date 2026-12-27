//! 纯 Rust 引文网络三栏交互视图（对齐 `literature-mcp`：左文献列表 / 中矢量画布 / 右节点详情）。

use crate::ai_state::AgentAction;
use crate::graph_canvas::render_graph_canvas;
use crate::graph_types::{CitationGraphViewState, GraphNodeView};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{CursorIcon, IconName, Ui};

/// 渲染全工作区引文网络及详情。
pub(crate) fn render_citation_graph_view(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let is_dark = state.theme_preset.is_dark();
    ui.column().fill().bg(palette.page_bg).children(|ui| {
        render_graph_header(ui, &mut state.graph_view, palette, actions);
        if !state.graph_view.nodes.is_empty() && state.graph_view.edges.is_empty() {
            ui.text(palette.t("无已验证的图内引用，仅显示孤立节点。", "No verified citations between these papers. Only isolated nodes are shown.")).text_sm().muted();
        }
        ui.row().fill().children(|ui| {
            render_graph_left_list(ui, &mut state.graph_view, palette);
            ui.column().fill().overflow_hidden().children(|ui| {
                ui.column().fill().overflow_hidden().children(|ui| {
                    render_graph_canvas(ui, &mut state.graph_view, palette, is_dark);
                });
                render_canvas_hint(ui, palette);
            });
            render_graph_right_detail(ui, &mut state.graph_view, palette, actions);
        });
    });
}

/// 在画布底部标出两种指针操作。
fn render_canvas_hint(ui: &mut Ui<'_>, palette: &UiPalette) {
    ui.row().w_fill().px(12).py(5).bg(palette.surface_2).children(|ui| {
        ui.text(palette.t("滚轮缩放 · 拖动画布", "Scroll to zoom · Drag to pan"))
            .text_sm().text_color(palette.text_secondary);
    });
}

/// 根据当前配色模式显示切换按钮。
fn color_label(graph: &CitationGraphViewState, palette: &UiPalette) -> &'static str {
    match graph.color_mode {
        crate::graph_types::GraphColorMode::ByYear => palette.t("按年份着色", "Color by year"),
        crate::graph_types::GraphColorMode::ByCommunity => palette.t("按社区着色", "Color by community"),
    }
}

/// 渲染引文网络顶部控制栏。
fn render_graph_header(ui: &mut Ui<'_>, graph: &mut CitationGraphViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    ui.row().w_fill().px(12).py(8).gap(8).items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(15).text_color(palette.accent_text);
        let title = if graph.title.is_empty() { palette.t("引文网络", "Citation graph") } else { &graph.title };
        ui.text(title).font_semibold().truncate();
        let counts = match palette.language {
            crate::UiLanguage::ZhCn => format!("{} 篇文献 · {} 条引用 · {} 个社区", graph.nodes.len(), graph.edges.len(), graph.community_count),
            crate::UiLanguage::EnUs => format!("{} papers · {} citations · {} communities", graph.nodes.len(), graph.edges.len(), graph.community_count),
        };
        ui.text(counts).text_sm().muted().truncate();
        ui.spacer();
        if ui.button(color_label(graph, palette)).outline().small().clicked() {
            graph.color_mode = graph.color_mode.toggle();
        }
        render_zoom_controls(ui, graph, palette);
        if ui.button(palette.t("导出 HTML", "Export HTML")).outline().small().clicked() {
            actions.push(UiAction::Integration(crate::IntegrationAction::RequestExportGraphHtml));
        }
        if ui.button(palette.t("返回文献库", "Back to library")).icon(IconName::Close).primary().small().clicked() {
            graph.open = false;
        }
    });
}

/// 渲染缩放和平移重置按钮。
fn render_zoom_controls(ui: &mut Ui<'_>, graph: &mut CitationGraphViewState, palette: &UiPalette) {
    if ui.button("−").outline().small().tooltip(palette.t("缩小画布", "Zoom out")).clicked() { graph.set_zoom(graph.zoom - 0.18); }
    if ui.button("+").outline().small().tooltip(palette.t("放大画布", "Zoom in")).clicked() { graph.set_zoom(graph.zoom + 0.18); }
    if ui.button(palette.t("重置视图", "Reset view")).ghost().small().clicked() {
        graph.reset_viewport();
    }
}

/// 渲染左栏：本图文献过滤列表（点击同步高亮画布对应节点）。
fn render_graph_left_list(ui: &mut Ui<'_>, graph: &mut CitationGraphViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    let q = graph.filter_query.trim().to_ascii_lowercase();
    let list: Vec<GraphNodeView> = graph.nodes.iter()
        .filter(|n| q.is_empty() || n.title.to_ascii_lowercase().contains(&q) || n.authors.to_ascii_lowercase().contains(&q))
        .cloned().collect();
    ui.column().w(250).h_fill().p(8).gap(6).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.text(format_args!("{} ({})", palette.t("本图文献", "Papers"), list.len())).text_sm().font_semibold();
        ui.text_input(&mut graph.filter_query).placeholder(palette.t("过滤标题或作者…", "Filter by title or author…")).w_fill().small();
        ui.scroll().fill().gap(4).children(|ui| {
            for n in &list {
                let selected = graph.selected_node_id.as_deref() == Some(n.id.as_str());
                if render_graph_list_row(ui, n, selected, palette) {
                    graph.selected_node_id = Some(n.id.clone());
                }
            }
        });
    });
}

/// 展示原始标题与节点角色。
fn render_graph_list_row(ui: &mut Ui<'_>, n: &GraphNodeView, selected: bool, palette: &UiPalette) -> bool {
    let bg = if selected { palette.accent_soft } else { palette.surface_2 };
    let (_, resp) = ui.column().w_fill().px(8).py(6).gap(2).rounded(7)
        .bg(bg).hover(|s| s.bg(palette.accent_soft))
        .children_with_response(|ui| {
            if selected {
                ui.text(&n.title).text_sm().font_semibold().text_color(palette.accent_text).truncate();
            } else {
                ui.text(&n.title).text_sm().truncate();
            }
            let role = if n.seed { palette.t("★ 种子 · ", "★ Seed · ") }
                else if n.is_bridge { palette.t("◆ 关键桥 · ", "◆ Bridge · ") } else { "" };
            let yr = n.year.map(|y| y.to_string()).unwrap_or_else(|| "—".into());
            ui.text(format_args!("{role}{yr} · {} {}", n.cited_by, palette.t("被引", "citations"))).text_sm().muted().truncate();
        });
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    resp.clicked()
}

/// 渲染右栏：当前选中节点文献详情、指标卡片、一跳关联跳转与「收入主库」入口。
fn render_graph_right_detail(ui: &mut Ui<'_>, graph: &mut CitationGraphViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let node = graph.selected_node_id.as_deref()
        .and_then(|id| graph.nodes.iter().find(|n| n.id == id))
        .or_else(|| graph.nodes.first())
        .cloned();
    ui.column().w(292).h_fill().p(10).gap(8).bg(palette.card_bg).border(1, border).children(|ui| {
        let Some(n) = node else {
            ui.text(palette.t("点击画布中的文献节点查看详情。", "Click a paper on the canvas to see details.")).text_sm().muted();
            return;
        };
        ui.scroll().fill().gap(8).children(|ui| {
            render_node_meta_header(ui, &n, palette);
            render_node_metrics_grid(ui, &n, palette);
            if !n.abstract_text.is_empty() {
                ui.text(palette.t("摘要", "Abstract")).text_sm().font_semibold().muted();
                ui.column().w_fill().p(8).rounded(7).bg(palette.surface_2).children(|ui| {
                    ui.text(&n.abstract_text).text_sm();
                });
            }
            render_neighbor_jump_list(ui, graph, &n.id, palette);
            if ui.button(palette.t("收入正式主文献库", "Save to library")).icon(IconName::Plus).primary().small().w_fill().clicked() {
                actions.push(UiAction::Agent(AgentAction::CollectGraphWork(n.id.clone())));
            }
        });
    });
}

/// 渲染节点标题、角色徽标（种子/关键桥/社区）与作者期刊行。
fn render_node_meta_header(ui: &mut Ui<'_>, n: &GraphNodeView, palette: &UiPalette) {
    ui.flow().w_fill().gap(4).children(|ui| {
        if n.seed {
            ui.row().px(6).py(2).rounded(999).bg(palette.accent_soft).children(|ui| {
                ui.text(palette.t("种子文献", "Seed paper")).text_sm().text_color(palette.accent_text).font_semibold();
            });
        }
        if n.is_bridge {
            ui.row().px(6).py(2).rounded(999).bg(palette.amber_soft).children(|ui| {
                ui.text(palette.t("关键桥节点", "Key bridge")).text_sm().text_color(palette.amber_text).font_semibold();
            });
        }
        ui.row().px(6).py(2).rounded(999).bg(palette.surface_2).children(|ui| {
            ui.text(format_args!("{} #{}", palette.t("社区", "Community"), n.community + 1)).text_sm().muted();
        });
    });
    ui.text(&n.title).font_bold();
    let yr = n.year.map(|y| y.to_string()).unwrap_or_else(|| palette.t("年份未知", "Unknown year").into());
    ui.text(format_args!("{} · {} · {}", n.authors, yr, n.venue)).text_sm().muted();
}

/// 渲染节点量化指标小卡（总被引、库内被引、库内引用、PageRank）。
fn render_node_metrics_grid(ui: &mut Ui<'_>, n: &GraphNodeView, palette: &UiPalette) {
    ui.row().w_fill().gap(6).children(|ui| {
        for (lbl, val) in [
            (palette.t("总被引", "Cited"), n.cited_by.to_string()),
            (palette.t("图内被引", "In"), n.in_deg.to_string()),
            (palette.t("图内引用", "Out"), n.out_deg.to_string()),
            ("PageRank", format!("{:.3}", n.page_rank)),
        ] {
            ui.column().w_fill().p(6).rounded(7).bg(palette.surface_2).children(|ui| {
                ui.text(lbl).text_sm().muted();
                ui.text(val).font_semibold();
            });
        }
    });
}

/// 渲染当前节点在图内直接相连的施引/被引文献快捷跳转按钮。
fn render_neighbor_jump_list(ui: &mut Ui<'_>, graph: &mut CitationGraphViewState, node_id: &str, palette: &UiPalette) {
    let related_ids: Vec<String> = graph.edges.iter()
        .filter_map(|e| if e.from == node_id { Some(e.to.clone()) } else if e.to == node_id { Some(e.from.clone()) } else { None })
        .take(6).collect();
    if related_ids.is_empty() {
        return;
    }
    ui.text(format_args!("{} ({})", palette.t("直接关联文献", "Related papers"), related_ids.len())).text_sm().font_semibold().muted();
    for rid in related_ids {
        if let Some(title) = graph.nodes.iter().find(|x| x.id == rid).map(|x| x.title.clone()) {
            let (_, resp) = ui.row().w_fill().px(8).py(5).rounded(6).bg(palette.surface_2)
                .hover(|s| s.bg(palette.accent_soft))
                .children_with_response(|ui| {
                    ui.text(format_args!("→ {title}")).text_sm().truncate();
                });
            if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
            if resp.clicked() {
                graph.selected_node_id = Some(rid);
            }
        }
    }
}
