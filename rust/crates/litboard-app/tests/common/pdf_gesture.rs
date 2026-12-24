//! 将 PDF 文本边界投影到离屏画布，执行真实鼠标拖选。

use cpui::{Context, Offscreen, Rect, accesskit::Role};
use litboard_app::LitBoardApp;
use litboard_reader_pdf::PdfDocument;
use std::path::Path;

/// 拖选当前 PDF 页面中的指定文本。
pub fn drag_pdf_text(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, path: &Path, text: &str) {
    let page = app.state.view.reader_tabs[0].page_index;
    drag_pdf_text_at(ctx, target, app, path, page, text);
}

/// 拖选同一画布内可见的指定页面。
pub fn drag_pdf_text_at(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, path: &Path, page_index: usize, text: &str) {
    for _ in 0..3 { ctx.frame(target, app); }
    let tab = &app.state.view.reader_tabs[0];
    let label = format!("PDF {}/{}", page_index + 1, tab.page_count);
    let page = page_rect(ctx, &label);
    let [x, y] = tab.viewport_origin;
    let viewport = Rect::new(x, y, f32::from(tab.viewport_w_px), f32::from(tab.viewport_h_px));
    let bounds = tab.page_bounds_list.get(page_index).copied().unwrap_or(tab.page_bounds);
    let (start, end) = text_drag_points(path, page_index, bounds, page, text);
    assert!(viewport.contains(start.0, start.1) && viewport.contains(end.0, end.1), "text outside reader viewport");
    ctx.input.pointer = Some(start);
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    assert_eq!(app.state.view.reader_tabs[0].drag_page_index, Some(page_index), "press missed PDF canvas");
    ctx.input.pointer = Some(end);
    ctx.frame(target, app);
    assert!(!app.state.view.reader_tabs[0].selection_rects.is_empty(), "no live selection while mouse was held");
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
    assert!(app.state.view.reader_tabs[0].drag_page_index.is_none(), "release did not finalize the drag");
    ctx.frame(target, app);
}

/// 从无障碍树获取页位图边界。
fn page_rect(ctx: &Context, label: &str) -> Rect {
    let bounds = ctx.accessibility().nodes.iter().find_map(|(_, node)| {
        (node.role() == Role::Image && node.label() == Some(label)).then(|| node.bounds()).flatten()
    }).expect("PDF page image in accessibility tree");
    Rect::new(bounds.x0 as f32, bounds.y0 as f32, (bounds.x1 - bounds.x0) as f32, (bounds.y1 - bounds.y0) as f32)
}

/// 将文本命中边界转为拖选起止点。
fn text_drag_points(path: &Path, index: usize, bounds: [f64; 4], page: Rect, text: &str) -> ((f32, f32), (f32, f32)) {
    let bytes = std::fs::read(path).expect("read test PDF");
    let doc = PdfDocument::open(&bytes).expect("open test PDF");
    let rects = doc.search_page_rects(index, text).expect("text geometry");
    let [first, ..] = rects.as_slice() else { panic!("missing text geometry for {text}") };
    let last = rects.last().expect("text terminus");
    let [left, bottom, right, top] = bounds;
    let x = |point: f64| page.x + (page.w as f64 * (point - left) / (right - left)) as f32;
    let y = |rect: &[f64; 4]| page.y + (page.h as f64 * (top - (rect[1] + rect[3]) / 2.0) / (top - bottom)) as f32;
    ((x((first[0] - 3.0).max(left)), y(first)), (x((last[2] + 3.0).min(right)), y(last)))
}
