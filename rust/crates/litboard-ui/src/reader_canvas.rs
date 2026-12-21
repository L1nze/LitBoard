//! PDF 阅读画布交互层：高清位图叠层绘制已有批注、检索命中、划词蓝选区与鼠标拖拽框选。

use crate::reader_types::{ReaderAction, ReaderAnnotOverlay, ReaderTabView, ReaderToolMode};
use crate::state::UiAction;
use cpui::{Bitmap, Color, CursorIcon, Font, Painter, Path, Rect, StrokeStyle, Ui};

/// 渲染带交互叠加层的 PDF 页面画布（底部高清位图 + 顶部批注/选区/框选鼠标层）。
pub(crate) fn render_interactive_pdf_page(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    bitmap: &Bitmap,
    disp_w: f32,
    disp_h: f32,
    actions: &mut Vec<UiAction>,
) {
    let pointer = ui.pointer();
    let overlays = tab.page_ann_overlays.clone();
    let search_rects = tab.search_hit_rects.clone();
    let sel_rects = tab.selection_rects.clone();
    let bounds = tab.page_bounds;
    let drag_box = active_drag_norm_rect(tab);
    let tool_mode = tab.tool_mode;
    let mut canvas_resp = None;

    ui.column().w(disp_w).h(disp_h).children(|ui| {
        ui.image(bitmap).size(disp_w, disp_h);
        ui.column().absolute().left(0).top(0).w(disp_w).h(disp_h).children(|ui| {
            let resp = ui.canvas(disp_w, disp_h).paint(|p| {
                paint_annotations(p, &overlays, bounds, disp_w, disp_h);
                paint_pdf_rects(p, &search_rects, bounds, disp_w, disp_h, Color::hex(0xf59e0b).alpha(0.32), Some(Color::hex(0xd97706).alpha(0.7)));
                paint_pdf_rects(p, &sel_rects, bounds, disp_w, disp_h, Color::hex(0x3b82f6).alpha(0.30), None);
                if tool_mode == ReaderToolMode::FormulaCrop && let Some(norm) = drag_box {
                    paint_live_drag_rect(p, norm, disp_w, disp_h, tool_mode);
                }
            });
            canvas_resp = Some(resp);
        });
    });

    if let Some(resp) = canvas_resp {
        handle_canvas_pointer(ui, tab, resp, pointer, actions);
    }
}

/// 渲染双页并排模式下的右侧辅助页纸面位图与页码注脚。
pub(crate) fn render_secondary_pdf_page(
    ui: &mut Ui<'_>,
    bitmap: &Bitmap,
    size: (f32, f32),
    paper_bg: Color,
    border: Color,
    pages: (usize, usize),
) {
    ui.column().p(6).gap(4).rounded(8).bg(paper_bg).border(1, border).shadow_sm().children(|ui| {
        ui.image(bitmap).size(size.0, size.1);
        ui.text(format_args!("第 {} / {} 页（双页并排）", pages.0, pages.1)).text_sm().muted();
    });
}

/// 处理画布鼠标悬停光标、按下起拖、实时框选与松手分发精确划词或公式识图动作。
fn handle_canvas_pointer(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    resp: cpui::Response,
    pointer: Option<(f32, f32)>,
    actions: &mut Vec<UiAction>,
) {
    if resp.hovered() {
        let icon = match tab.tool_mode {
            ReaderToolMode::TextSelect => CursorIcon::Text,
            ReaderToolMode::FormulaCrop => CursorIcon::Crosshair,
        };
        ui.set_cursor(icon);
    }
    let rect = resp.rect();
    if rect.w <= 1.0 || rect.h <= 1.0 {
        return;
    }
    let norm = pointer.map(|(px, py)| [
        ((px - rect.x) / rect.w).clamp(0.0, 1.0),
        ((py - rect.y) / rect.h).clamp(0.0, 1.0),
    ]);
    if resp.pressed() && let Some(pt) = norm {
        let prev = tab.drag_current_norm;
        if tab.drag_anchor_norm.is_none() {
            tab.drag_anchor_norm = Some(pt);
        }
        tab.drag_current_norm = Some(pt);
        if tab.tool_mode == ReaderToolMode::TextSelect
            && let Some(a) = tab.drag_anchor_norm
            && prev.is_none_or(|p| (p[0] - pt[0]).abs() > 0.002 || (p[1] - pt[1]).abs() > 0.002)
        {
            dispatch_text_stream(tab, a, pt, false, actions);
        }
    } else if resp.released() {
        if let Some(a) = tab.drag_anchor_norm.take() {
            let b = norm.or(tab.drag_current_norm.take()).unwrap_or(a);
            tab.drag_current_norm = None;
            dispatch_drag_selection(tab, a, b, actions);
        }
    } else if !resp.pressed() && tab.drag_anchor_norm.is_some() {
        tab.drag_anchor_norm = None;
        tab.drag_current_norm = None;
    }
}

/// 分发按阅读流起止点的实时或定稿划词动作。
fn dispatch_text_stream(tab: &mut ReaderTabView, a: [f32; 2], b: [f32; 2], finalize: bool, actions: &mut Vec<UiAction>) {
    if (a[0] - b[0]).abs() < 0.003 && (a[1] - b[1]).abs() < 0.003 {
        if finalize { tab.selection_rects.clear(); }
        return;
    }
    actions.push(UiAction::Reader(ReaderAction::SelectTextStream {
        tab_id: tab.id.clone(),
        start_norm_bp: [to_bp(a[0]), to_bp(a[1])],
        end_norm_bp: [to_bp(b[0]), to_bp(b[1])],
        finalize,
    }));
}

/// 根据当前工具模式将松手后的起止点分发为流式划词定稿或公式截屏识别动作。
fn dispatch_drag_selection(tab: &mut ReaderTabView, a: [f32; 2], b: [f32; 2], actions: &mut Vec<UiAction>) {
    if tab.tool_mode == ReaderToolMode::TextSelect {
        dispatch_text_stream(tab, a, b, true, actions);
        return;
    }
    let (x0, y0, x1, y1) = (a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1]));
    if (x1 - x0) < 0.004 && (y1 - y0) < 0.004 {
        return;
    }
    actions.push(UiAction::Reader(ReaderAction::CropRecognizeFormula {
        tab_id: tab.id.clone(),
        norm_rect_bp: [to_bp(x0), to_bp(y0), to_bp(x1), to_bp(y1)],
    }));
}

/// 将归一化 `[0..1]` 浮点坐标量化为 `0..=10000` 万分比整数。
fn to_bp(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 10_000.0).round() as u16
}

/// 计算正在进行中的归一化拖拽选框 `[x0, y0, x1, y1]`。
fn active_drag_norm_rect(tab: &ReaderTabView) -> Option<[f32; 4]> {
    let a = tab.drag_anchor_norm?;
    let b = tab.drag_current_norm.unwrap_or(a);
    Some([a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])])
}

/// 将本页已有批注（高亮填充、下划线描边、笔记左侧色条）按真实 PDF 坐标叠画到页面上。
fn paint_annotations(
    p: &mut Painter<'_>,
    overlays: &[ReaderAnnotOverlay],
    bounds: [f64; 4],
    disp_w: f32,
    disp_h: f32,
) {
    for ann in overlays {
        let base = Color::hex(ann.color_hex);
        for &r in &ann.rects {
            let Some(px) = pdf_rect_to_canvas(r, bounds, disp_w, disp_h) else { continue };
            match ann.kind.as_str() {
                "underline" => {
                    let y = px.y + px.h - 1.5;
                    p.rect(Rect::new(px.x, y, px.w, 2.2), base.alpha(0.90));
                }
                "note" => {
                    p.rounded(px, 2.0, base.alpha(0.20));
                    p.rect(Rect::new(px.x, px.y, 3.0, px.h), base.alpha(0.92));
                }
                _ => {
                    p.rounded(px, 2.0, base.alpha(0.32));
                }
            }
        }
    }
}

/// 按给定填充色与可选边框色批量绘制 PDF 坐标矩形（用于划词蓝选区与检索命中高亮）。
fn paint_pdf_rects(
    p: &mut Painter<'_>,
    rects: &[[f64; 4]],
    bounds: [f64; 4],
    disp_w: f32,
    disp_h: f32,
    fill: Color,
    stroke: Option<Color>,
) {
    for &r in rects {
        let Some(px) = pdf_rect_to_canvas(r, bounds, disp_w, disp_h) else { continue };
        p.rounded(px, 2.0, fill);
        if let Some(col) = stroke {
            stroke_rect_box(p, px, 1.0, col);
        }
    }
}

/// 绘制鼠标拖拽中的实时框选区域（划词模式蓝色、框选识公式模式紫色带标签）。
fn paint_live_drag_rect(
    p: &mut Painter<'_>,
    norm: [f32; 4],
    disp_w: f32,
    disp_h: f32,
    mode: ReaderToolMode,
) {
    let rect = Rect::new(
        norm[0] * disp_w,
        norm[1] * disp_h,
        ((norm[2] - norm[0]) * disp_w).max(2.0),
        ((norm[3] - norm[1]) * disp_h).max(2.0),
    );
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
    path.move_to(r.x, r.y)
        .line_to(r.x + r.w, r.y)
        .line_to(r.x + r.w, r.y + r.h)
        .line_to(r.x, r.y + r.h)
        .close();
    p.stroke_path(&path, StrokeStyle::new(width), color);
}

/// 将 PDF 坐标系（左下原点 `[x0, y0, x1, y1]`）精确投影到顶左原点画布像素矩形。
fn pdf_rect_to_canvas(r: [f64; 4], bounds: [f64; 4], disp_w: f32, disp_h: f32) -> Option<Rect> {
    let pw = (bounds[2] - bounds[0]).max(1.0);
    let ph = (bounds[3] - bounds[1]).max(1.0);
    let x0 = ((r[0] - bounds[0]) / pw) as f32 * disp_w;
    let x1 = ((r[2] - bounds[0]) / pw) as f32 * disp_w;
    let y0 = ((ph - (r[3] - bounds[1])) / ph) as f32 * disp_h;
    let y1 = ((ph - (r[1] - bounds[1])) / ph) as f32 * disp_h;
    let w = (x1 - x0).max(2.0);
    let h = (y1 - y0).max(2.0);
    if x1 < 0.0 || y1 < 0.0 || x0 > disp_w || y0 > disp_h {
        return None;
    }
    Some(Rect::new(x0.clamp(0.0, disp_w), y0.clamp(0.0, disp_h), w.min(disp_w), h.min(disp_h)))
}
