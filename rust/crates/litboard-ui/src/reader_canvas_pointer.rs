//! 区分真实链接点击、拖动选区和公式框选。

use super::{dispatch_drag_selection, dispatch_text_stream, marks::hit};
use crate::reader_types::{ReaderAction, ReaderTabView, ReaderToolMode};
use crate::state::UiAction;
use cpui::{CursorIcon, Rect, Response, Ui};

/// 按实际画布尺寸检查拖动距离。
fn dragged(rect: Rect, a: [f32; 2], b: [f32; 2]) -> bool {
    ((a[0] - b[0]) * rect.w).hypot((a[1] - b[1]) * rect.h) >= 3.0
}

/// 保留初始按压点并记录已发生的拖动。
fn press(tab: &mut ReaderTabView, page: usize, rect: Rect, pt: [f32; 2], actions: &mut Vec<UiAction>) {
    if tab.drag_anchor_norm.is_none() {
        (tab.drag_anchor_norm, tab.drag_page_index) = (Some(pt), Some(page));
        tab.pdf_dragged = false;
        (tab.popover.open, tab.popover.note_open) = (false, false);
        tab.invalidate_translation();
    }
    if tab.drag_page_index != Some(page) { return; }
    let Some(a) = tab.drag_anchor_norm else { return };
    let prev = tab.drag_current_norm.replace(pt);
    tab.pdf_dragged |= dragged(rect, a, pt);
    if tab.pdf_dragged && tab.tool_mode == ReaderToolMode::TextSelect && prev != Some(pt) {
        dispatch_text_stream(tab, page, a, pt, false, actions);
    }
}

/// 按下和释放均在同一链接内才触发。
fn release(tab: &mut ReaderTabView, page: usize, point: Option<[f32; 2]>, resp: Response, host: Rect, actions: &mut Vec<UiAction>) {
    let (start, last) = (tab.drag_anchor_norm.take(), tab.drag_current_norm.take());
    tab.drag_page_index = None;
    let Some(a) = start else { return };
    let b = point.or(last).unwrap_or(a);
    let rect = resp.rect();
    if tab.tool_mode == ReaderToolMode::TextSelect && !tab.pdf_dragged && !dragged(rect, a, b)
        && resp.clicked() && resp.hovered() && point.is_some()
        && let Some(link_index) = hit(tab, page, a).filter(|&i| hit(tab, page, b) == Some(i)) {
        tab.selection_rects.clear();
        actions.push(UiAction::Reader(ReaderAction::FollowPdfLink { tab_id: tab.id.clone(), page_index: page, link_index }));
        return;
    }
    dispatch_drag_selection(tab, page, a, b, rect, host, actions);
}

/// 处理悬停、按压和释放。
pub(super) fn handle_canvas_pointer(
    ui: &mut Ui<'_>, tab: &mut ReaderTabView, page: usize, resp: Response, host: Rect,
    pointer: Option<(f32, f32)>, actions: &mut Vec<UiAction>,
) {
    let rect = resp.rect();
    if rect.w <= 1.0 || rect.h <= 1.0 { return; }
    let point = pointer.map(|(x, y)| [((x - rect.x) / rect.w).clamp(0., 1.), ((y - rect.y) / rect.h).clamp(0., 1.)]);
    if resp.hovered() {
        let cursor = match tab.tool_mode {
            ReaderToolMode::FormulaCrop => CursorIcon::Crosshair,
            ReaderToolMode::TextSelect if point.and_then(|p| hit(tab, page, p)).is_some() => CursorIcon::Pointer,
            ReaderToolMode::TextSelect => CursorIcon::Text,
        };
        ui.set_cursor(cursor);
    }
    if resp.pressed() && let Some(pt) = point { press(tab, page, rect, pt, actions); }
    if tab.drag_page_index != Some(page) { return; }
    if resp.released() {
        release(tab, page, point, resp, host, actions);
    } else if !resp.pressed() {
        (tab.drag_page_index, tab.drag_anchor_norm, tab.drag_current_norm) = (None, None, None);
    }
}
