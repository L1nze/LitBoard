//! 纯 Rust 引文网络三栏交互视图（对齐 `literature-mcp`：左文献列表 / 中矢量画布 / 右节点详情）。

use crate::ai_state::AgentAction;
use crate::graph_canvas::render_graph_canvas;
use crate::graph_types::{CitationGraphViewState, GraphNodeView};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{CursorIcon, IconName, Ui};

/// 渲染全工作区三栏引文网络视图（左本图文献、中交互矢量画布、右选中节点学术详情）。
pub(crate) fn render_citation_graph_view(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let is_dark = state.theme_preset.is_dark();
    ui.column().fill().bg(palette.page_bg).children(|ui| {
        render_graph_header(ui, &mut state.graph_view, palette);
        ui.row().fill().children(|ui| {
            render_graph_left_list(ui, &mut state.graph_view, palette);
            ui.column().fill().children(|ui| {
                render_graph_canvas(ui, &mut state.graph_view, palette, is_dark);
            });
            render_graph_right_detail(ui, &mut state.graph_view, palette, actions);
        });
    });
}

/// 渲染引文网络顶部控制栏（标题统计、配色模式切换、缩放/平移重置与返回文献库）。
fn render_graph_header(ui: &mut Ui<'_>, graph: &mut CitationGraphViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    ui.row().w_fill().px(12).py(8).gap(8).items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(15).text_color(palette.accent_text);
        ui.text(&graph.title).font_semibold();
        ui.text(format_args!("{} 篇文献 · {} 条引用 · {} 个社区", graph.nodes.len(), graph.edges.len(), graph.community_count))
            .text_sm().muted();
        ui.spacer();
        if ui.button(graph.color_mode.label()).outline().small().clicked() {
            graph.color_mode = graph.color_mode.toggle();
        }
        if ui.button("−").outline().small().tooltip("缩小画布").clicked() {
            graph.zoom = (graph.zoom - 0.18).max(0.55);
        }
        if ui.button("+").outline().small().tooltip("放大画布").clicked() {
            graph.zoom = (graph.zoom + 0.18).min(2.4);
        }
        if ui.button("重置视图").ghost().small().clicked() {
            graph.zoom = 1.0;
            graph.pan_x = 0.0;
            graph.pan_y = 0.0;
        }
        if ui.button("返回文献库").icon(IconName::Close).primary().small().clicked() {
            graph.open = false;
        }
    });
}

/// 渲染左栏：本图文献过滤列表（点击同步高亮画布对应节点）。
fn render_graph_left_list(ui: &mut Ui<'_>, graph: &mut CitationGraphViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    let q = graph.filter_query.trim().to_ascii_lowercase();
    let list: Vec<GraphNodeView> = graph.nodes.iter()
        .filter(|n| q.is_empty() || n.title.to_ascii_lowercase().contains(&q) || n.authors.to_ascii_lowercase().contains(&q))
        .cloned().collect();
    ui.column().w(250).h_fill().p(8).gap(6).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.text(format_args!("本图文献 ({})", list.len())).text_sm().font_semibold();
        ui.text_input(&mut graph.filter_query).placeholder("过滤标题或作者…").w_fill().small();
        ui.scroll().fill().gap(4).children(|ui| {
            for n in &list {
                let selected = graph.selected_node_id.as_deref() == Some(n.id.as_str());
                let bg = if selected { palette.accent_soft } else { palette.surface_2 };
                let (_, resp) = ui.column().w_fill().px(8).py(6).gap(2).rounded(7)
                    .bg(bg).hover(|s| s.bg(palette.accent_soft))
                    .children_with_response(|ui| {
                        if selected {
                            ui.text(&n.title).text_sm().font_semibold().text_color(palette.accent_text).truncate();
                        } else {
                            ui.text(&n.title).text_sm().truncate();
                        }
                        let role = if n.seed { "★ 种子 · " } else if n.is_bridge { "◆ 关键桥 · " } else { "" };
                        let yr = n.year.map(|y| y.to_string()).unwrap_or_else(|| "—".into());
                        ui.text(format_args!("{role}{yr} · {} 被引", n.cited_by)).text_sm().muted().truncate();
                    });
                if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
                if resp.clicked() {
                    graph.selected_node_id = Some(n.id.clone());
                }
            }
        });
    });
}

/// 渲染右栏：当前选中节点文献详情、指标卡片、一跳关联跳转与「收入主库」入口。
fn render_graph_right_detail(
    ui: &mut Ui<'_>,
    graph: &mut CitationGraphViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let node = graph.selected_node_id.as_deref()
        .and_then(|id| graph.nodes.iter().find(|n| n.id == id))
        .or_else(|| graph.nodes.first())
        .cloned();
    ui.column().w(292).h_fill().p(10).gap(8).bg(palette.card_bg).border(1, border).children(|ui| {
        let Some(n) = node else {
            ui.text("点击画布中的文献节点查看详情。").text_sm().muted();
            return;
        };
        ui.scroll().fill().gap(8).children(|ui| {
            render_node_meta_header(ui, &n, palette);
            render_node_metrics_grid(ui, &n, palette);
            if !n.abstract_text.is_empty() {
                ui.text("摘要").text_sm().font_semibold().muted();
                ui.column().w_fill().p(8).rounded(7).bg(palette.surface_2).children(|ui| {
                    ui.text(&n.abstract_text).text_sm();
                });
            }
            render_neighbor_jump_list(ui, graph, &n.id, palette);
            if ui.button("收入正式主文献库").icon(IconName::Plus).primary().small().w_fill().clicked() {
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
                ui.text("种子文献").text_sm().text_color(palette.accent_text).font_semibold();
            });
        }
        if n.is_bridge {
            ui.row().px(6).py(2).rounded(999).bg(palette.amber_soft).children(|ui| {
                ui.text("关键桥节点").text_sm().text_color(palette.amber_text).font_semibold();
            });
        }
        ui.row().px(6).py(2).rounded(999).bg(palette.surface_2).children(|ui| {
            ui.text(format_args!("社区 #{}", n.community + 1)).text_sm().muted();
        });
    });
    ui.text(&n.title).font_bold();
    let yr = n.year.map(|y| y.to_string()).unwrap_or_else(|| "年份未知".into());
    ui.text(format_args!("{} · {} · {}", n.authors, yr, n.venue)).text_sm().muted();
}

/// 渲染节点量化指标小卡（总被引、库内被引、库内引用、PageRank）。
fn render_node_metrics_grid(ui: &mut Ui<'_>, n: &GraphNodeView, palette: &UiPalette) {
    ui.row().w_fill().gap(6).children(|ui| {
        for (lbl, val) in [
            ("总被引", n.cited_by.to_string()),
            ("图内被引", n.in_deg.to_string()),
            ("图内引用", n.out_deg.to_string()),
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
    ui.text(format_args!("直接关联文献 ({})", related_ids.len())).text_sm().font_semibold().muted();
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
