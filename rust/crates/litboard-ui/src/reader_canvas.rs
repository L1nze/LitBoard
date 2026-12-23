//! PDF 阅读画布交互层：连续多页尺寸计算、位图叠加批注/检索/划词选区与拖拽定稿锚点。

use crate::reader_types::{ReaderAction, ReaderAnnotOverlay, ReaderTabView, ReaderToolMode};
use crate::state::UiAction;
use cpui::{Bitmap, Color, CursorIcon, Font, Painter, Path, Rect, StrokeStyle, Ui};

/// 连续垂直滚动单行排布描述（单页模式 1 页/行，双页并排 2 页/行）。
#[derive(Debug, Clone)]
pub(crate) struct ReaderPageRow {
    /// 本行起始纵向逻辑偏移（像素）。
    pub top_y: f32,
    /// 本行整体高度（含纸面卡片内边距与页脚）。
    pub height: f32,
    /// 本行包含的 `(page_index, disp_w, disp_h)` 列表（1 或 2 项）。
    pub items: Vec<(usize, f32, f32)>,
}

/// 按逻辑 PDF 点尺寸、当前缩放百分比与旋转角度计算精确显示宽高（96/72 CSS 标准）。
pub(crate) fn page_display_size(bounds: [f64; 4], zoom_pct: u16, rotation_deg: u16) -> (f32, f32) {
    let raw_w = (bounds[2] - bounds[0]).clamp(120.0, 2000.0) as f32;
    let raw_h = (bounds[3] - bounds[1]).clamp(120.0, 2000.0) as f32;
    let (pt_w, pt_h) = if rotation_deg % 180 == 90 { (raw_h, raw_w) } else { (raw_w, raw_h) };
    let scale = f32::from(zoom_pct.clamp(50, 300)) / 100.0;
    let disp_w = (pt_w * (96.0 / 72.0) * scale).clamp(200.0, 2800.0);
    let disp_h = (disp_w * (pt_h / pt_w.max(1.0))).clamp(200.0, 4000.0);
    (disp_w, disp_h)
}

/// 构建连续滚动全文档行排布表并返回 `(rows, max_row_width)`。
pub(crate) fn build_page_rows(tab: &ReaderTabView) -> (Vec<ReaderPageRow>, f32) {
    let count = tab.page_count.max(1);
    let step = if tab.spread_two_page { 2 } else { 1 };
    let (mut rows, mut y, mut max_w) = (Vec::with_capacity(count.div_ceil(step)), 12.0f32, 240.0f32);
    for start in (0..count).step_by(step) {
        let mut items = Vec::with_capacity(step);
        let (mut row_h, mut row_w) = (0.0f32, 0.0f32);
        for p in start..(start + step).min(count) {
            let b = tab.page_bounds_list.get(p).copied().unwrap_or(tab.page_bounds);
            let (w, h) = page_display_size(b, tab.zoom_pct, tab.rotation_deg);
            items.push((p, w, h));
            row_h = row_h.max(h + 36.0);
            row_w += w + 14.0 + if p > start { 12.0 } else { 0.0 };
        }
        max_w = max_w.max(row_w);
        rows.push(ReaderPageRow { top_y: y, height: row_h, items });
        y += row_h + 12.0;
    }
    (rows, max_w)
}

const PREFETCH_PX: f32 = 320.0;

/// 按跳页目标提前裁剪，避免预取旧页面。
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_continuous_rows(
    ui: &mut Ui<'_>, tab: &mut ReaderTabView, rows: &[ReaderPageRow], max_row_w: f32, host_rect: Rect,
    paper_bg: Color, border: Color, visible_pages: &mut Vec<usize>, missing_pages: &mut Vec<usize>, actions: &mut Vec<UiAction>,
) {
    let sy = tab.pending_scroll_to_page.and_then(|p| rows.iter().find(|r| r.items.iter().any(|i| i.0 == p)))
        .map_or(tab.scroll_y, |r| (r.top_y - 12.0).max(0.0));
    let (vp_h, vp_w) = (host_rect.h, host_rect.w);
    let (band_top, band_bot) = (sy - PREFETCH_PX, sy + vp_h + PREFETCH_PX);
    let left_pad = if vp_w > max_row_w + 24.0 { (vp_w - max_row_w) * 0.5 } else { 12.0 };
    ui.column().w(max_row_w + left_pad + 12.0).pl(left_pad).pr(12.0).py(12.0).gap(12).children(|ui| {
        for row in rows {
            if row.top_y + row.height < band_top || row.top_y > band_bot { ui.column().w(max_row_w).h(row.height); continue; }
            let in_view = row.top_y + row.height >= sy && row.top_y <= sy + vp_h;
            ui.row().h(row.height).gap(12).items_start().children(|ui| {
                for &(p, disp_w, disp_h) in &row.items {
                    if in_view { visible_pages.push(p); }
                    render_page_card(ui, tab, p, (disp_w, disp_h), host_rect, paper_bg, border, missing_pages, actions);
                }
            });
        }
    });
}

/// 渲染单张纸面卡片（已缓存走高清交互画布，未缓存输出精确尺寸占位并登记按需光栅化）。
#[allow(clippy::too_many_arguments)]
fn render_page_card(
    ui: &mut Ui<'_>, tab: &mut ReaderTabView, p: usize, size: (f32, f32), host_rect: Rect,
    paper_bg: Color, border: Color, missing_pages: &mut Vec<usize>, actions: &mut Vec<UiAction>,
) {
    let total = tab.page_count.max(1);
    let bmp_opt = tab.page_bitmaps.get(&p).cloned().or_else(|| (p == tab.page_index).then(|| tab.page_bitmap.clone()).flatten());
    ui.column().p(6).gap(4).rounded(8).bg(paper_bg).border(1, border).children(|ui| {
        if let Some(bmp) = bmp_opt {
            render_interactive_pdf_page(ui, tab, p, &bmp, size.0, size.1, host_rect, actions);
        } else {
            missing_pages.push(p);
            ui.column().w(size.0).h(size.1).items_center().justify_center().children(|ui| {
                ui.text(format_args!("第 {} / {total} 页 · 正在渲染…", p + 1)).text_sm().muted();
            });
        }
        ui.text(format_args!("第 {} / {total} 页 · {}% · {}°", p + 1, tab.zoom_pct, tab.rotation_deg)).text_sm().muted();
    });
}

/// 对齐物理像素，避免一像素误差触发整页重采样。
fn align_page_edge(logical: f32, pixels: u32, scale: f32) -> f32 {
    let physical = logical * scale;
    if (physical - pixels as f32).abs() <= 2.0 { (pixels as f32 + 0.01) / scale } else { logical }
}

/// 小数偏移不得让高清位图触发缩小重采样。
#[test]
fn fractional_page_edges_keep_native_pixels() {
    for (points, pixels, scale) in [(1189.6, 1785, 1.5), (1683.6, 2526, 1.5), (793.3, 992, 1.25)] {
        let aligned = align_page_edge(points, pixels, scale);
        for origin in [0.0_f32, 12.25, 222.5, 4160.7] {
            let width = ((origin + aligned) * scale).round() - (origin * scale).round();
            assert_eq!(width, pixels as f32);
        }
    }
    assert_eq!(align_page_edge(500.0, 2000, 1.5), 500.0);
}

/// 对齐页面底图和交互叠加层。
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_interactive_pdf_page(
    ui: &mut Ui<'_>, tab: &mut ReaderTabView, page_index: usize, bitmap: &Bitmap, disp_w: f32, disp_h: f32, host_rect: Rect, actions: &mut Vec<UiAction>,
) {
    let (pointer, tool_mode) = (ui.pointer(), tab.tool_mode);
    let (w, h) = bitmap.size();
    let disp_w = align_page_edge(disp_w, w, ui.scale_factor());
    let disp_h = align_page_edge(disp_h, h, ui.scale_factor());
    let overlays = tab.page_ann_overlays_map.get(&page_index).cloned()
        .unwrap_or_else(|| if page_index == tab.page_index { tab.page_ann_overlays.clone() } else { Vec::new() });
    let search_rects = if page_index == tab.page_index { tab.search_hit_rects.clone() } else { Vec::new() };
    let sel_rects = if page_index == tab.selection_page_index { tab.selection_rects.clone() } else { Vec::new() };
    let bounds = tab.page_bounds_list.get(page_index).copied().unwrap_or(tab.page_bounds);
    let drag_box = (tab.drag_page_index == Some(page_index)).then(|| active_drag_norm_rect(tab)).flatten();
    let mut canvas_resp = None;
    ui.column().w(disp_w).h(disp_h).children(|ui| {
        ui.image(bitmap).size(disp_w, disp_h);
        ui.column().absolute().left(0).top(0).w(disp_w).h(disp_h).children(|ui| {
            canvas_resp = Some(ui.canvas(disp_w, disp_h).paint(|p| {
                paint_annotations(p, &overlays, bounds, disp_w, disp_h);
                paint_pdf_rects(p, &search_rects, bounds, disp_w, disp_h, Color::hex(0xf59e0b).alpha(0.32), Some(Color::hex(0xd97706).alpha(0.7)));
                paint_pdf_rects(p, &sel_rects, bounds, disp_w, disp_h, Color::hex(0x3b82f6).alpha(0.30), None);
                if tool_mode == ReaderToolMode::FormulaCrop && let Some(norm) = drag_box { paint_live_drag_rect(p, norm, disp_w, disp_h, tool_mode); }
            }));
        });
    });
    if let Some(resp) = canvas_resp { handle_canvas_pointer(ui, tab, page_index, resp, host_rect, pointer, actions); }
}

/// 处理单个可见页画布的悬停光标、拖拽起止、实时蓝选区、空白关闭弹层与松手定稿锚点。
fn handle_canvas_pointer(
    ui: &mut Ui<'_>, tab: &mut ReaderTabView, page_index: usize, resp: cpui::Response, host_rect: Rect, pointer: Option<(f32, f32)>, actions: &mut Vec<UiAction>,
) {
    if resp.hovered() { ui.set_cursor(match tab.tool_mode { ReaderToolMode::TextSelect => CursorIcon::Text, ReaderToolMode::FormulaCrop => CursorIcon::Crosshair }); }
    let rect = resp.rect();
    if rect.w <= 1.0 || rect.h <= 1.0 { return; }
    let norm = pointer.map(|(px, py)| [((px - rect.x) / rect.w).clamp(0.0, 1.0), ((py - rect.y) / rect.h).clamp(0.0, 1.0)]);
    if resp.pressed() && let Some(pt) = norm {
        let prev = tab.drag_current_norm;
        if tab.drag_anchor_norm.is_none() {
            (tab.drag_anchor_norm, tab.drag_page_index, tab.selection_page_index) = (Some(pt), Some(page_index), page_index);
            (tab.popover.open, tab.popover.note_open) = (false, false);
        }
        if tab.drag_page_index == Some(page_index) {
            tab.drag_current_norm = Some(pt);
            if tab.tool_mode == ReaderToolMode::TextSelect && let Some(a) = tab.drag_anchor_norm && prev.is_none_or(|p| (p[0] - pt[0]).abs() > 0.002 || (p[1] - pt[1]).abs() > 0.002) {
                dispatch_text_stream(tab, page_index, a, pt, false, actions);
            }
        }
    } else if resp.released() && tab.drag_page_index == Some(page_index) {
        let (a_opt, b_opt) = (tab.drag_anchor_norm.take(), norm.or(tab.drag_current_norm.take()));
        (tab.drag_page_index, tab.drag_current_norm) = (None, None);
        if let Some(a) = a_opt { dispatch_drag_selection(tab, page_index, a, b_opt.unwrap_or(a), rect, host_rect, actions); }
    } else if !resp.pressed() && tab.drag_page_index == Some(page_index) {
        (tab.drag_page_index, tab.drag_anchor_norm, tab.drag_current_norm) = (None, None, None);
    }
}

/// 分发按阅读流起止点的实时或定稿划词动作（微小点击自动清空选区并关闭弹层）。
fn dispatch_text_stream(tab: &mut ReaderTabView, page_index: usize, a: [f32; 2], b: [f32; 2], finalize: bool, actions: &mut Vec<UiAction>) {
    tab.selection_page_index = page_index;
    if (a[0] - b[0]).abs() < 0.003 && (a[1] - b[1]).abs() < 0.003 {
        if finalize {
            tab.selection_rects.clear();
            (tab.popover.open, tab.popover.note_open) = (false, false);
        }
        return;
    }
    actions.push(UiAction::Reader(ReaderAction::SelectTextStream {
        tab_id: tab.id.clone(),
        start_norm_bp: [to_bp(a[0]), to_bp(a[1])],
        end_norm_bp: [to_bp(b[0]), to_bp(b[1])],
        finalize,
    }));
}

/// 松手后计算视口内悬浮弹层锚点并派发划词定稿或公式截屏识别动作。
fn dispatch_drag_selection(
    tab: &mut ReaderTabView,
    page_index: usize,
    a: [f32; 2],
    b: [f32; 2],
    page_rect: Rect,
    host_rect: Rect,
    actions: &mut Vec<UiAction>,
) {
    if tab.tool_mode == ReaderToolMode::TextSelect {
        let ax = (page_rect.x + a[0].min(b[0]) * page_rect.w) - host_rect.x;
        let ay = (page_rect.y + a[1].max(b[1]) * page_rect.h) - host_rect.y + 26.0;
        (tab.popover.anchor_vp, tab.popover.page_index, tab.popover.note_open) = ([ax, ay], page_index, false);
        dispatch_text_stream(tab, page_index, a, b, true, actions);
        return;
    }
    let (x0, y0, x1, y1) = (a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1]));
    if (x1 - x0) < 0.004 && (y1 - y0) < 0.004 { return; }
    tab.selection_page_index = page_index;
    actions.push(UiAction::Reader(ReaderAction::CropRecognizeFormula {
        tab_id: tab.id.clone(),
        norm_rect_bp: [to_bp(x0), to_bp(y0), to_bp(x1), to_bp(y1)],
    }));
}

/// 将归一化 `[0..1]` 浮点坐标量化为 `0..=10000` 万分比整数。
fn to_bp(v: f32) -> u16 { (v.clamp(0.0, 1.0) * 10_000.0).round() as u16 }

/// 计算正在进行中的归一化拖拽选框 `[x0, y0, x1, y1]`。
fn active_drag_norm_rect(tab: &ReaderTabView) -> Option<[f32; 4]> {
    let a = tab.drag_anchor_norm?;
    let b = tab.drag_current_norm.unwrap_or(a);
    Some([a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])])
}

/// 将本页已有批注（高亮填充、下划线描边、笔记左侧色条）按真实 PDF 坐标叠画到页面上。
fn paint_annotations(p: &mut Painter<'_>, overlays: &[ReaderAnnotOverlay], bounds: [f64; 4], disp_w: f32, disp_h: f32) {
    for ann in overlays {
        let base = Color::hex(ann.color_hex);
        for &r in &ann.rects {
            let Some(px) = pdf_rect_to_canvas(r, bounds, disp_w, disp_h) else { continue };
            match ann.kind.as_str() {
                "underline" => p.rect(Rect::new(px.x, px.y + px.h - 1.5, px.w, 2.2), base.alpha(0.90)),
                "note" => {
                    p.rounded(px, 2.0, base.alpha(0.20));
                    p.rect(Rect::new(px.x, px.y, 3.0, px.h), base.alpha(0.92));
                }
                _ => p.rounded(px, 2.0, base.alpha(0.32)),
            }
        }
    }
}

/// 按给定填充色与可选边框色批量绘制 PDF 坐标矩形（用于划词蓝选区与检索命中高亮）。
fn paint_pdf_rects(p: &mut Painter<'_>, rects: &[[f64; 4]], bounds: [f64; 4], disp_w: f32, disp_h: f32, fill: Color, stroke: Option<Color>) {
    for &r in rects {
        let Some(px) = pdf_rect_to_canvas(r, bounds, disp_w, disp_h) else { continue };
        p.rounded(px, 2.0, fill);
        if let Some(col) = stroke { stroke_rect_box(p, px, 1.0, col); }
    }
}

/// 绘制鼠标拖拽中的实时框选区域（框选识公式模式紫色带标签）。
fn paint_live_drag_rect(p: &mut Painter<'_>, norm: [f32; 4], disp_w: f32, disp_h: f32, mode: ReaderToolMode) {
    let rect = Rect::new(norm[0] * disp_w, norm[1] * disp_h, ((norm[2] - norm[0]) * disp_w).max(2.0), ((norm[3] - norm[1]) * disp_h).max(2.0));
    let (fill, border, badge) = match mode {
        ReaderToolMode::TextSelect => (Color::hex(0x3b82f6).alpha(0.18), Color::hex(0x2563eb).alpha(0.88), None),
        ReaderToolMode::FormulaCrop => (Color::hex(0x8b5cf6).alpha(0.15), Color::hex(0x7c3aed).alpha(0.92), Some("框选识公式 / 识图")),
    };
    p.rect(rect, fill);
    stroke_rect_box(p, rect, 1.6, border);
    if let Some(label) = badge {
        let pill = Rect::new(rect.x, (rect.y - 18.0).max(2.0), 106.0, 16.0);
        p.rounded(pill, 4.0, border);
        p.text(Font::ui(10.0), (pill.x + 6.0, pill.y + 2.0), label, Color::hex(0xffffff));
    }
}

/// 使用闭合折线路径描边矩形外框。
fn stroke_rect_box(p: &mut Painter<'_>, r: Rect, width: f32, color: Color) {
    let mut path = Path::new();
    path.move_to(r.x, r.y).line_to(r.x + r.w, r.y).line_to(r.x + r.w, r.y + r.h).line_to(r.x, r.y + r.h).close();
    p.stroke_path(&path, StrokeStyle::new(width), color);
}

/// 将 PDF 坐标系（左下原点 `[x0, y0, x1, y1]`）精确投影到顶左原点画布像素矩形。
fn pdf_rect_to_canvas(r: [f64; 4], bounds: [f64; 4], disp_w: f32, disp_h: f32) -> Option<Rect> {
    let (pw, ph) = ((bounds[2] - bounds[0]).max(1.0), (bounds[3] - bounds[1]).max(1.0));
    let x0 = ((r[0] - bounds[0]) / pw) as f32 * disp_w;
    let x1 = ((r[2] - bounds[0]) / pw) as f32 * disp_w;
    let y0 = ((ph - (r[3] - bounds[1])) / ph) as f32 * disp_h;
    let y1 = ((ph - (r[1] - bounds[1])) / ph) as f32 * disp_h;
    let (w, h) = ((x1 - x0).max(2.0), (y1 - y0).max(2.0));
    if x1 < 0.0 || y1 < 0.0 || x0 > disp_w || y0 > disp_h { return None; }
    Some(Rect::new(x0.clamp(0.0, disp_w), y0.clamp(0.0, disp_h), w.min(disp_w), h.min(disp_h)))
}
