//! 绘制引文网络并处理画布上的缩放、拖动和选点。

#[path = "graph_gestures.rs"]
mod gestures;

use crate::graph_types::{CitationGraphViewState, GraphColorMode, GraphNodeView};
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, FillRule, Font, LineCap, Painter, Path, Rect, Sizing, StrokeStyle, Ui};
use gestures::{GraphGesture, projection_center, projection_height};
use std::collections::{HashMap, HashSet};

/// 社区低饱和学术调色板（莫兰迪蓝、琥珀、松绿、绛紫、陶红、青灰）。
const COMMUNITY_HEX: &[u32] = &[0x3B6EA5, 0xC8833B, 0x3D8B74, 0x7C5BA6, 0xB85A5A, 0x5B7D8C];

/// 渲染可缩放、拖动及选点的引文画布。
pub(crate) fn render_graph_canvas(
    ui: &mut Ui<'_>,
    graph: &mut CitationGraphViewState,
    palette: &UiPalette,
    is_dark: bool,
) {
    let (pointer, scroll) = (ui.pointer(), ui.input().scroll);
    let mut gesture = ui.local("citation-graph-input", GraphGesture::default);
    let mut dragged = false;
    let canvas = ui.canvas(Sizing::FILL, Sizing::FILL).track_pointer()
        .aria_label(palette.t("引文画布", "Citation canvas"));
    let response = canvas.paint(|p| {
        let (w, h) = p.size();
        if w <= 16.0 || h <= 16.0 { return; }
        dragged = gesture.update(graph, p.response(), pointer, scroll);
        paint_graph(p, graph, if dragged { None } else { pointer }, palette, is_dark);
    });
    ui.local_mut("citation-graph-input", GraphGesture::default, |state| *state = gesture);
    if dragged && response.pressed() { ui.set_cursor(CursorIcon::Grabbing); }
    else if response.hovered() {
        let cursor = if graph.hovered_node_id.is_some() { CursorIcon::Pointer } else { CursorIcon::Grab };
        ui.set_cursor(cursor);
    }
}

/// 用应用手势后的视口投影、绘制并点选。
fn paint_graph(p: &mut Painter<'_>, graph: &mut CitationGraphViewState, pointer: Option<(f32, f32)>, palette: &UiPalette, dark: bool) {
    let (w, h) = p.size();
    let nodes = &graph.nodes;
    let edges = &graph.edges;
    let coords = project_node_coords(nodes, w, h, graph.zoom, graph.pan_x, graph.pan_y);
    let response = p.response();
    let rect = response.rect();
    graph.hovered_node_id = pointer.filter(|_| response.hovered())
        .and_then(|(x, y)| hit_test_node(nodes, &coords, x - rect.x, y - rect.y));
    if response.clicked() && let Some(id) = &graph.hovered_node_id {
        graph.selected_node_id = Some(id.clone());
    }
    let selected = graph.selected_node_id.as_deref();
    let focus = graph.hovered_node_id.as_deref().or(selected);
    let dim = graph.hovered_node_id.is_some();
    let neighbors = build_focus_neighborhood(focus, edges);
    let (min, max) = year_bounds(nodes);
    draw_dot_backdrop(p, w, h, palette, dark);
    draw_community_auras(p, nodes, &coords, dark);
    draw_curved_edges(p, edges, &coords, focus, dim, dark);
    draw_graph_nodes(p, nodes, &coords, focus, &neighbors, selected, dim, graph.color_mode, min, max, dark);
    draw_node_labels(p, nodes, &coords, focus, &neighbors, dim, palette, dark);
    draw_canvas_legend(p, w, h, min, max, graph.community_count, graph.color_mode, palette, dark);
}

/// 将归一化节点映射到缩放平移后的画布。
fn project_node_coords(nodes: &[GraphNodeView], w: f32, h: f32, zoom: f32, pan_x: f32, pan_y: f32) -> HashMap<String, (f32, f32)> {
    let usable_h = projection_height(h);
    let (cx, cy) = projection_center(w, h);
    nodes.iter().map(|n| {
        let x = cx + (n.norm_x * w - cx) * zoom + pan_x;
        let y = cy + (n.norm_y * usable_h + 8.0 - cy) * zoom + pan_y;
        (n.id.clone(), (x, y))
    }).collect()
}

/// 命中测试：返回指针下方最近的节点 ID（带 4px 舒适点击容差）。
fn hit_test_node(nodes: &[GraphNodeView], coords: &HashMap<String, (f32, f32)>, lx: f32, ly: f32) -> Option<String> {
    let mut best: Option<(&str, f32)> = None;
    for n in nodes {
        let Some(&(nx, ny)) = coords.get(&n.id) else { continue };
        let dist = ((lx - nx).powi(2) + (ly - ny).powi(2)).sqrt();
        if dist <= n.radius + 5.0 && best.is_none_or(|(_, d)| dist < d) {
            best = Some((&n.id, dist));
        }
    }
    best.map(|(id, _)| id.to_string())
}

/// 收集焦点节点及其一跳施引/被引邻居集合。
fn build_focus_neighborhood<'a>(focus: Option<&'a str>, edges: &'a [crate::graph_types::GraphEdgeView]) -> HashSet<&'a str> {
    let mut set = HashSet::new();
    let Some(fid) = focus else { return set };
    set.insert(fid);
    for e in edges {
        if e.from == fid { set.insert(e.to.as_str()); }
        if e.to == fid { set.insert(e.from.as_str()); }
    }
    set
}

/// 绘制低对比度科研画布微点阵底纹。
fn draw_dot_backdrop(p: &mut Painter<'_>, w: f32, h: f32, palette: &UiPalette, is_dark: bool) {
    p.rect(Rect::new(0.0, 0.0, w, h), palette.page_bg);
    let dot_col = if is_dark { Color::hex(0x94A3B8).alpha(0.11) } else { Color::hex(0x64748B).alpha(0.14) };
    let step = 24.0;
    let mut y = 16.0;
    while y < h - 8.0 {
        let mut x = 16.0;
        while x < w - 8.0 {
            p.rounded(Rect::new(x, y, 1.5, 1.5), 1.0, dot_col);
            x += step;
        }
        y += step;
    }
}

/// 在每个引文社区质心背后绘制柔和半透明簇光晕，增强研究流派空间可读性。
fn draw_community_auras(p: &mut Painter<'_>, nodes: &[GraphNodeView], coords: &HashMap<String, (f32, f32)>, is_dark: bool) {
    let mut clusters: HashMap<usize, Vec<(f32, f32)>> = HashMap::new();
    for n in nodes {
        if let Some(&pt) = coords.get(&n.id) {
            clusters.entry(n.community).or_default().push(pt);
        }
    }
    for (cid, pts) in clusters {
        if pts.len() < 2 { continue; }
        let (sx, sy) = pts.iter().fold((0.0, 0.0), |acc, &(x, y)| (acc.0 + x, acc.1 + y));
        let (cx, cy) = (sx / pts.len() as f32, sy / pts.len() as f32);
        let max_d = pts.iter().map(|&(x, y)| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()).fold(24.0f32, f32::max);
        let r = (max_d + 28.0).min(170.0);
        let tint = Color::hex(COMMUNITY_HEX[cid % COMMUNITY_HEX.len()]).alpha(if is_dark { 0.075 } else { 0.055 });
        p.rounded(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), r, tint);
    }
}

/// 用抗锯齿二次贝塞尔弧线绘制全部有向引文边，并在焦点一跳边与强边上绘制方向箭头。
fn draw_curved_edges(p: &mut Painter<'_>, edges: &[crate::graph_types::GraphEdgeView], coords: &HashMap<String, (f32, f32)>, focus: Option<&str>, hover_dim: bool, is_dark: bool) {
    let base_rgb = if is_dark { 0x94A3B8 } else { 0x445269 };
    for e in edges {
        let (Some(&(x1, y1)), Some(&(x2, y2))) = (coords.get(&e.from), coords.get(&e.to)) else { continue };
        let active = focus.is_some_and(|f| e.from == f || e.to == f);
        let alpha = if active { 0.86 } else if hover_dim { 0.06 } else { 0.22 + e.strength * 0.30 };
        let width = if active { 2.0 } else { 0.8 + e.strength * 0.95 };
        let col = if active { Color::hex(if is_dark { 0x60A5FA } else { 0x2563EB }).alpha(alpha) } else { Color::hex(base_rgb).alpha(alpha) };
        let (mx, my) = bezier_ctrl(x1, y1, x2, y2);
        let mut path = Path::new();
        path.move_to(x1, y1).quad_to(mx, my, x2, y2);
        p.stroke_path(&path, StrokeStyle::new(width).cap(LineCap::Round), col);
        if active || (!hover_dim && e.strength > 0.35) {
            draw_arrow_tip(p, mx, my, x2, y2, col);
        }
    }
}

/// 绘制节点本体（柔和投影、填充色、高对比描边、种子双环与关键桥金环）。
#[allow(clippy::too_many_arguments)]
fn draw_graph_nodes(p: &mut Painter<'_>, nodes: &[GraphNodeView], coords: &HashMap<String, (f32, f32)>, focus: Option<&str>, focus_set: &HashSet<&str>, selected: Option<&str>, hover_dim: bool, mode: GraphColorMode, min_yr: i32, max_yr: i32, is_dark: bool) {
    for n in nodes {
        let Some(&(x, y)) = coords.get(&n.id) else { continue };
        let in_focus = !hover_dim || focus.is_none() || focus_set.contains(n.id.as_str());
        let is_sel = selected == Some(n.id.as_str());
        let alpha = if in_focus { 1.0 } else { 0.24 };
        let fill = node_fill_color(n, mode, min_yr, max_yr, is_dark).alpha(alpha);
        let r = n.radius;
        if in_focus {
            p.rounded(Rect::new(x - r, y - r + 2.0, r * 2.0, r * 2.0), r, Color::hex(0x0F172A).alpha(0.16));
        }
        p.rounded(Rect::new(x - r, y - r, r * 2.0, r * 2.0), r, fill);
        let ring_col = if is_dark { Color::hex(0x1E293B) } else { Color::hex(0xFFFFFF) };
        p.circle((x, y), r, 1.8, ring_col.alpha(alpha));
        if n.seed {
            p.circle((x, y), r + 3.5, 2.0, Color::hex(if is_dark { 0x60A5FA } else { 0x1D4ED8 }).alpha(alpha));
        } else if n.is_bridge {
            p.circle((x, y), r + 3.2, 1.8, Color::hex(0xD97706).alpha(alpha));
        }
        if is_sel {
            p.circle((x, y), r + 6.5, 2.2, Color::hex(if is_dark { 0x93C5FD } else { 0x2563EB }).alpha(0.95));
        }
    }
}

/// 按优先级绘制零重叠半透明药丸节点标签（焦点/种子/高被引优先，碰撞自动跳过）。
#[allow(clippy::too_many_arguments)]
fn draw_node_labels(p: &mut Painter<'_>, nodes: &[GraphNodeView], coords: &HashMap<String, (f32, f32)>, focus: Option<&str>, focus_set: &HashSet<&str>, hover_dim: bool, palette: &UiPalette, is_dark: bool) {
    let font = Font::ui(10.0);
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_key(|&i| {
        let n = &nodes[i];
        let p0 = if focus == Some(n.id.as_str()) { 0 } else if n.seed { 1 } else if n.is_bridge { 2 } else { 3 };
        (p0, std::cmp::Reverse(n.cited_by))
    });
    let mut placed: Vec<Rect> = Vec::new();
    for i in order {
        let n = &nodes[i];
        let is_focused = focus == Some(n.id.as_str()) || (focus.is_some() && focus_set.contains(n.id.as_str()));
        if !n.show_label && !is_focused { continue; }
        let Some(&(x, y)) = coords.get(&n.id) else { continue };
        let (pw, ph) = (p.measure(font, &n.short_label) + 10.0, 16.0);
        let rect = Rect::new(x - pw * 0.5, y + n.radius + 5.0, pw, ph);
        if !is_focused && placed.iter().any(|r| rects_overlap(*r, rect)) { continue; }
        placed.push(rect);
        let dim = hover_dim && !is_focused;
        let pill_bg = if is_dark { Color::hex(0x0F172A).alpha(if dim { 0.22 } else { 0.86 }) } else { Color::hex(0xFFFFFF).alpha(if dim { 0.30 } else { 0.92 }) };
        p.rounded(rect, 8.0, pill_bg);
        p.text(font, (rect.x + 5.0, rect.y + 2.0), &n.short_label, if dim { palette.text_secondary.alpha(0.35) } else { p.theme().foreground });
    }
}

/// 判定两个标签矩形（附带 2px 缓冲间距）是否重叠。
fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.x - 2.0 < b.x + b.w && a.x + a.w + 2.0 > b.x && a.y - 2.0 < b.y + b.h && a.y + a.h + 2.0 > b.y
}

/// 在画布左下角绘制科研图例卡（年份色带 / 社区数 / 种子与桥接环释义）。
#[allow(clippy::too_many_arguments)]
fn draw_canvas_legend(p: &mut Painter<'_>, _w: f32, h: f32, min_yr: i32, max_yr: i32, communities: usize, mode: GraphColorMode, palette: &UiPalette, is_dark: bool) {
    let card = Rect::new(12.0, (h - 76.0).max(8.0), 210.0, 64.0);
    let bg = if is_dark { Color::hex(0x1E293B).alpha(0.88) } else { Color::hex(0xFFFFFF).alpha(0.92) };
    p.rounded(card, 8.0, bg);
    let f = Font::ui(9.5);
    let title = if mode == GraphColorMode::ByYear {
        format!("{}{min_yr} → {max_yr}", palette.t("年份色阶：", "Year: "))
    } else {
        format!("{}{communities}{}", palette.t("引文社区：共 ", "Communities: "), palette.t(" 个研究簇", ""))
    };
    p.text(f, (card.x + 10.0, card.y + 8.0), &title, p.theme().foreground);
    for i in 0..12 {
        let t = i as f32 / 11.0;
        let col = if mode == GraphColorMode::ByYear { interpolate_year_color(t, is_dark) } else { Color::hex(COMMUNITY_HEX[i % COMMUNITY_HEX.len()]) };
        p.rect(Rect::new(card.x + 10.0 + i as f32 * 15.5, card.y + 25.0, 15.5, 6.0), col);
    }
    let key = palette.t("大小=被引(对数) · 蓝环=种子 · 金环=关键桥", "Size: log cites · Blue: seed · Gold: bridge");
    p.text(f, (card.x + 10.0, card.y + 38.0), key, palette.text_secondary);
}

/// 计算二次贝塞尔弧线的微弯控制点（避免直线交叉成团）。
fn bezier_ctrl(x1: f32, y1: f32, x2: f32, y2: f32) -> (f32, f32) {
    let (mx, my) = ((x1 + x2) * 0.5, (y1 + y2) * 0.5);
    let (dx, dy) = (x2 - x1, y2 - y1);
    (mx - dy * 0.14, my + dx * 0.14)
}

/// 在有向弧线近终点处绘制精巧三角形箭头。
pub(crate) fn draw_arrow_tip(p: &mut Painter<'_>, cx: f32, cy: f32, x2: f32, y2: f32, col: Color) {
    let (dx, dy) = (x2 - cx, y2 - cy);
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let (ux, uy) = (dx / len, dy / len);
    let (tx, ty) = (x2 - ux * 13.0, y2 - uy * 13.0);
    let mut tri = Path::new();
    tri.move_to(tx, ty)
        .line_to(tx - ux * 6.0 - uy * 3.0, ty - uy * 6.0 + ux * 3.0)
        .line_to(tx - ux * 6.0 + uy * 3.0, ty - uy * 6.0 - ux * 3.0)
        .close();
    p.fill_path(&tri, FillRule::NonZero, col);
}

/// 计算全部节点年份上下界。
fn year_bounds(nodes: &[GraphNodeView]) -> (i32, i32) {
    let mut lo = i32::MAX;
    let mut hi = i32::MIN;
    for y in nodes.iter().filter_map(|n| n.year) {
        lo = lo.min(y);
        hi = hi.max(y);
    }
    if lo > hi { (2020, 2025) } else { (lo, hi) }
}

/// 按年份色阶或社区色板计算节点填充色。
fn node_fill_color(n: &GraphNodeView, mode: GraphColorMode, min_yr: i32, max_yr: i32, is_dark: bool) -> Color {
    match mode {
        GraphColorMode::ByCommunity => Color::hex(COMMUNITY_HEX[n.community % COMMUNITY_HEX.len()]),
        GraphColorMode::ByYear => {
            let t = match n.year {
                Some(y) if max_yr > min_yr => ((y - min_yr) as f32 / (max_yr - min_yr) as f32).clamp(0.0, 1.0),
                _ => 0.45,
            };
            interpolate_year_color(t, is_dark)
        }
    }
}

/// 在浅蓝灰与深学术蓝之间平滑插值（对齐 `literature-mcp` 年份视觉语义）。
fn interpolate_year_color(t: f32, is_dark: bool) -> Color {
    let (r0, g0, b0, r1, g1, b1) = if is_dark { (148.0, 163.0, 184.0, 56.0, 189.0, 248.0) } else { (214.0, 226.0, 240.0, 34.0, 74.0, 136.0) };
    let r = (r0 + (r1 - r0) * t).round() as u32;
    let g = (g0 + (g1 - g0) * t).round() as u32;
    let b = (b0 + (b1 - b0) * t).round() as u32;
    Color::hex((r << 16) | (g << 8) | b)
}
