//! 引文网络图三栏视图与 CPUI Painter 交互式节点-边画布渲染器。

use crate::integration_state::{CitationGraphViewState, GraphNodeView, IntegrationAction};
use crate::state::UiAction;
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, Font, IconName, Rect, Sizing, Ui};

/// 社区配色表（区分最多 8 个研究社区并循环复用）。
const COMMUNITY_COLORS: [u32; 8] = [
    0x3b82f6, 0x10b981, 0xf59e0b, 0xef4444, 0x8b5cf6, 0x06b6d4, 0xec4899, 0x84cc16,
];

/// 按社区编号获取对应主题色。
pub(crate) fn community_color(community: usize) -> Color {
    Color::hex(COMMUNITY_COLORS[community % COMMUNITY_COLORS.len()])
}

/// 渲染引文网络图三栏主体（左侧本图论文列表、中间交互画布、右侧节点详情与指标）。
pub(crate) fn render_graph_body(
    ui: &mut Ui<'_>,
    graph: &mut CitationGraphViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().h(380).gap(10).items_stretch().children(|ui| {
        render_graph_paper_list(ui, graph, palette, actions);
        render_graph_canvas_panel(ui, graph, palette, actions);
        render_graph_detail_panel(ui, graph, palette);
    });
}

/// 渲染左侧「本图论文」列表与图统计摘要。
fn render_graph_paper_list(
    ui: &mut Ui<'_>,
    graph: &CitationGraphViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w(205).h_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        let title = palette.t("本图论文", "Papers");
        ui.text(format_args!("{title} ({})", graph.nodes.len())).text_sm().font_semibold();
        ui.text(format_args!(
            "{} {} · {} {} · {} {}",
            palette.t("边", "Edges"), graph.edges.len(),
            palette.t("社区", "Groups"), graph.community_count,
            palette.t("隐藏", "Hidden"), graph.hidden_nodes
        )).text_sm().muted();
        ui.scroll().w_fill().h_fill().children(|ui| {
            ui.column().w_fill().gap(4).children(|ui| {
                for node in &graph.nodes {
                    render_list_row(ui, node, graph.selected_node_id.as_deref(), palette, actions);
                }
            });
        });
    });
}

/// 渲染左侧列表中的单篇节点行。
fn render_list_row(
    ui: &mut Ui<'_>, node: &GraphNodeView, selected_id: Option<&str>,
    palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let selected = selected_id == Some(node.id.as_str());
    let bg = if selected { palette.accent_soft } else { palette.card_bg };
    let border = if selected { ui.theme().accent } else { ui.theme().border };
    let (_, resp) = ui.row().w_fill().px(6).py(5).gap(6).items_center().rounded(6).bg(bg).border(1, border)
        .children_with_response(|ui| {
            ui.canvas(8, 8).paint(|p| {
                p.rounded(Rect::new(0.0, 0.0, 8.0, 8.0), 4.0, community_color(node.community));
            });
            ui.column().w_fill().gap(1).children(|ui| {
                ui.text(&node.title).text_sm().font_semibold().truncate();
                let yr = node.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
                let degree = palette.t("度", "Degree");
                let group = palette.t("社区", "Group");
                ui.text(format_args!("{yr} · {degree} {} · {group} #{}", node.degree, node.community + 1)).text_sm().muted().truncate();
            });
        });
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if resp.clicked() {
        actions.push(UiAction::Integration(IntegrationAction::SelectGraphNode(Some(node.id.clone()))));
    }
}

/// 渲染中间交互式节点-边画布与底部图例。
fn render_graph_canvas_panel(
    ui: &mut Ui<'_>,
    graph: &CitationGraphViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w_fill().h_fill().p(6).gap(6).rounded(8).bg(palette.card_bg).border(1, border).children(|ui| {
        if graph.nodes.is_empty() {
            ui.column().fill().center().gap(6).children(|ui| {
                ui.icon(IconName::Share).size(24).text_color(palette.text_secondary);
                ui.text(palette.t("暂无可绘制的引文网络节点", "No nodes to display")).muted();
            });
        } else {
            render_interactive_canvas(ui, graph, palette, actions);
        }
        if graph.edges.is_empty() && !graph.nodes.is_empty() {
            ui.text(palette.t("无已验证的图内引用，仅显示孤立节点。", "No verified citations. Only isolated nodes are shown.")).text_sm().muted();
        }
        render_graph_legend(ui, graph, palette);
    });
}

/// 使用 CPUI Painter 绘制有向边、社区着色节点、种子外环与关键桥光环并支持点击选中。
fn render_interactive_canvas(
    ui: &mut Ui<'_>,
    graph: &CitationGraphViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let pointer = ui.pointer();
    let label_fg = ui.theme().foreground;
    let edge_color = ui.theme().border_strong.alpha(0.65);
    let accent = ui.theme().accent;
    let selected_id = graph.selected_node_id.clone();
    let resp = ui.canvas(Sizing::FILL, Sizing::FILL).track_pointer().paint(|p| {
        let (w, h) = p.size();
        if w < 20.0 || h < 20.0 {
            return;
        }
        draw_canvas_grid(p, w, h, palette.gridline);
        draw_graph_edges(p, graph, w, h, edge_color, accent, selected_id.as_deref());
        draw_graph_nodes(p, graph, w, h, selected_id.as_deref(), accent, label_fg);
    });
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    if resp.clicked()
        && let Some((px, py)) = pointer
        && let Some(hit_id) = hit_test_node(graph, resp.rect(), px, py)
    {
        actions.push(UiAction::Integration(IntegrationAction::SelectGraphNode(Some(hit_id))));
    }
}

/// 绘制淡色参考网格线提升节点空间层次感。
fn draw_canvas_grid(p: &mut cpui::Painter<'_>, w: f32, h: f32, grid: Color) {
    for step in 1..4 {
        let y = h * step as f32 / 4.0;
        p.line((12.0, y), (w - 12.0, y), 1.0, grid.alpha(0.45));
    }
}

/// 绘制全部有向引文边（关联选中节点的边以强调色加粗）。
fn draw_graph_edges(
    p: &mut cpui::Painter<'_>,
    graph: &CitationGraphViewState,
    w: f32,
    h: f32,
    edge_color: Color,
    accent: Color,
    selected_id: Option<&str>,
) {
    for edge in &graph.edges {
        let (Some(a), Some(b)) = (graph.nodes.get(edge.from_idx), graph.nodes.get(edge.to_idx)) else { continue };
        let p0 = map_coord(a, w, h);
        let p1 = map_coord(b, w, h);
        let active = selected_id.is_some_and(|sid| a.id == sid || b.id == sid);
        let color = if active { accent.alpha(0.85) } else { edge_color };
        p.line(p0, p1, if active { 1.8 } else { 1.0 }, color);
        crate::graph_canvas::draw_arrow_tip(p, p0.0, p0.1, p1.0, p1.1, color);
    }
}

/// 绘制全部节点圆盘、关键桥外圈、种子标识与简短标签。
fn draw_graph_nodes(
    p: &mut cpui::Painter<'_>,
    graph: &CitationGraphViewState,
    w: f32,
    h: f32,
    selected_id: Option<&str>,
    accent: Color,
    label_fg: Color,
) {
    for node in &graph.nodes {
        let (cx, cy) = map_coord(node, w, h);
        let r = node_radius(node);
        let fill = community_color(node.community);
        let is_selected = selected_id == Some(node.id.as_str());
        if node.is_key_bridge {
            p.circle((cx, cy), r + 4.5, 1.8, Color::hex(0xf59e0b));
        }
        p.rounded(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), r, fill.alpha(if is_selected { 1.0 } else { 0.88 }));
        if is_selected {
            p.circle((cx, cy), r + 2.5, 2.2, accent);
        } else if node.seed {
            p.circle((cx, cy), r + 1.5, 1.5, label_fg.alpha(0.85));
        }
        if is_selected || node.seed || node.is_key_bridge || graph.nodes.len() <= 24 {
            let label = short_title(&node.title, 14);
            p.text(Font::ui(10.0), (cx + r + 4.0, cy - 6.0), &label, label_fg);
        }
    }
}

/// 将归一化 `[0.0, 1.0]` 节点坐标映射到画布像素坐标。
fn map_coord(node: &GraphNodeView, w: f32, h: f32) -> (f32, f32) {
    let pad_x = 36.0_f32.min(w * 0.14);
    let pad_y = 26.0_f32.min(h * 0.14);
    (pad_x + node.x.clamp(0.0, 1.0) * (w - pad_x * 2.0), pad_y + node.y.clamp(0.0, 1.0) * (h - pad_y * 2.0))
}

/// 按综合重要性计算节点视觉半径。
fn node_radius(node: &GraphNodeView) -> f32 {
    (5.5 + node.importance as f32 * 6.5).clamp(5.5, 13.0)
}

/// 命中检测：查找距离点击位置最近的节点 ID。
fn hit_test_node(graph: &CitationGraphViewState, rect: Rect, px: f32, py: f32) -> Option<String> {
    let local_x = px - rect.x;
    let local_y = py - rect.y;
    let mut best: Option<(&str, f32)> = None;
    for node in &graph.nodes {
        let (cx, cy) = map_coord(node, rect.w, rect.h);
        let dist = ((local_x - cx).powi(2) + (local_y - cy).powi(2)).sqrt();
        let hit_r = node_radius(node) + 7.0;
        if dist <= hit_r && best.is_none_or(|(_, d)| dist < d) {
            best = Some((node.id.as_str(), dist));
        }
    }
    best.map(|(id, _)| id.to_owned())
}

/// 渲染画布底部社区与关键桥图例条。
fn render_graph_legend(ui: &mut Ui<'_>, graph: &CitationGraphViewState, palette: &UiPalette) {
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        for c in 0..graph.community_count.min(5) {
            ui.row().gap(4).items_center().children(|ui| {
                ui.canvas(8, 8).paint(|p| {
                    p.rounded(Rect::new(0.0, 0.0, 8.0, 8.0), 4.0, community_color(c));
                });
                ui.text(format_args!("{} #{}", palette.t("社区", "Community"), c + 1)).text_sm().muted();
            });
        }
        ui.spacer();
        ui.text(palette.t("金环=关键桥节点 · 正文色细环=种子", "Gold ring: key bridge · Text-colored ring: seed"))
            .text_sm().text_color(palette.text_secondary);
    });
}

/// 渲染右侧选中节点详情、度/PageRank/介数指标与所属社区卡片。
fn render_graph_detail_panel(ui: &mut Ui<'_>, graph: &CitationGraphViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    let selected = graph.selected_node_id.as_deref()
        .and_then(|id| graph.nodes.iter().find(|n| n.id == id))
        .or_else(|| graph.nodes.first());
    ui.column().w(225).h_fill().p(10).gap(8).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.text(palette.t("节点指标与社区", "Node metrics and community")).text_sm().font_semibold();
        let Some(node) = selected else {
            ui.text(palette.t("点击画布或左侧列表中的论文节点查看指标。", "Select a paper on the canvas or in the list to see its metrics.")).text_sm().muted();
            return;
        };
        ui.text(&node.title).font_semibold();
        let role = if node.is_key_bridge { palette.t("关键桥节点", "Key bridge") }
            else if node.seed { palette.t("种子文献", "Seed paper") } else { palette.t("扩展节点", "Expanded node") };
        ui.row().px(6).py(2).rounded(999).bg(palette.accent_soft).children(|ui| {
            ui.text(format_args!("{} #{} · {role}", palette.t("社区", "Community"), node.community + 1)).text_sm().text_color(palette.accent_text);
        });
        ui.separator();
        render_metrics(ui, node, palette);
    });
}

/// 展示节点的引用与网络指标。
fn render_metrics(ui: &mut Ui<'_>, node: &GraphNodeView, palette: &UiPalette) {
    let year = node.year.map_or_else(|| palette.t("未知", "Unknown").into(), |y| y.to_string());
    metric_line(ui, palette.t("发表年份", "Year"), &year);
    metric_line(ui, palette.t("全局被引", "Citations"), &node.cited_by.to_string());
    let degree = match palette.language {
        crate::UiLanguage::ZhCn => format!("总 {} (入 {} / 出 {})", node.degree, node.in_deg, node.out_deg),
        crate::UiLanguage::EnUs => format!("{} (in {} / out {})", node.degree, node.in_deg, node.out_deg),
    };
    metric_line(ui, palette.t("图内度数", "Degree"), &degree);
    metric_line(ui, "PageRank", &format!("{:.4}", node.page_rank));
    metric_line(ui, palette.t("桥接介数", "Betweenness"), &format!("{:.3}", node.bridge_score));
    metric_line(ui, palette.t("综合重要性", "Importance"), &format!("{:.3}", node.importance));
}

/// 渲染单行键值对指标。
fn metric_line(ui: &mut Ui<'_>, label: &str, value: &str) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.text(label).text_sm().muted();
        ui.spacer();
        ui.text(value).text_sm().font_semibold().mono();
    });
}

/// 截断画布内节点标签文本。
fn short_title(title: &str, max_chars: usize) -> String {
    let mut chars = title.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}
