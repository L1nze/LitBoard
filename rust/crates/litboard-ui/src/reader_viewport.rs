//! 同步 PDF 窗格视口、横滚与缩放定稿。

use super::apply_zoom_preview;
use crate::{ReaderAction, ReaderTabView, UiAction};
use cpui::{Rect, Response, Ui};
use std::time::Duration;

/// 首帧用窗格尺寸估算虚拟页面范围。
pub(super) fn estimate(ui: &mut Ui<'_>, tab: &ReaderTabView) -> Rect {
    let w = if tab.viewport_w_px > 0 { f32::from(tab.viewport_w_px) } else { ui.available_width().max(1.0) };
    let h = if tab.viewport_h_px > 0 { f32::from(tab.viewport_h_px) } else { ui.window_size().1 };
    Rect::new(tab.viewport_origin[0], tab.viewport_origin[1], w, h)
}

/// 采集真实视口并处理同一画布内的手势。
pub(super) fn sync_input(ui: &mut Ui<'_>, tab: &mut ReaderTabView, host: &Response, scroll: &Response, actions: &mut Vec<UiAction>) {
    let rect = host.rect();
    measure(ui, tab, rect, actions);
    if rect.w <= 1.0 || rect.h <= 1.0 { return; }
    let (shift, command, dy, dx) = { let i = ui.input(); (i.shift, i.command, i.scroll, i.scroll_x) };
    let hovered = ui.pointer().is_some_and(|(x, y)| rect.contains(x, y));
    if hovered && shift && !command && dy.abs() > dx.abs() && dy.abs() > 0.1 {
        ui.set_scroll_offset_x(scroll, (ui.scroll_offset_x(scroll) + dy).max(0.0));
        ui.set_scroll_offset(scroll, (ui.scroll_offset(scroll) - dy).max(0.0));
    }
    if let Some(pinch) = ui.pinch_on(host) && (pinch.factor - 1.0).abs() > 0.005 {
        let scaled = (f32::from(tab.zoom_pct) * pinch.factor).round() as u16;
        let next = if pinch.factor > 1.0 { scaled.max(tab.zoom_pct + 10) }
            else { scaled.min(tab.zoom_pct.saturating_sub(10)) };
        apply_zoom_preview(ui, tab, next);
    }
}

/// 取得设备像素倍率并报告布局变化。
fn measure(ui: &Ui<'_>, tab: &mut ReaderTabView, rect: Rect, actions: &mut Vec<UiAction>) {
    let pixels = |extent: f32| extent.round().clamp(0.0, f32::from(u16::MAX)) as u16;
    let (width, height) = (pixels(rect.w), pixels(rect.h));
    if height >= 40 { (tab.viewport_h_px, tab.viewport_origin) = (height, [rect.x, rect.y]); }
    let scale = (ui.scale_factor() * 100.0).round().clamp(100.0, 250.0) as u16;
    let width_changed = tab.viewport_w_px.abs_diff(width) >= 12;
    if width >= 120 && tab.zoom_dirty_at.is_none() && (!tab.fit_width_applied || tab.render_dpr_x100 != scale || width_changed) {
        actions.push(UiAction::Reader(ReaderAction::SyncViewport { tab_id: tab.id.clone(), viewport_w_px: width, scale_x100: scale }));
    }
}

/// 等缩放稳定后重新生成可见位图。
pub(super) fn settle_zoom(ui: &mut Ui<'_>, tab: &mut ReaderTabView, visible: &[usize], missing: &[usize], actions: &mut Vec<UiAction>) {
    let Some(dirty_at) = tab.zoom_dirty_at else {
        if !missing.is_empty() {
            actions.push(UiAction::Reader(ReaderAction::EnsurePagesRendered { tab_id: tab.id.clone(), pages: missing.to_vec() }));
        }
        return;
    };
    let remaining = 0.1 - (ui.elapsed().as_secs_f64() - dirty_at);
    if remaining > 0.0 {
        ui.request_repaint_after(Duration::from_secs_f64(remaining.max(0.016)));
        return;
    }
    tab.zoom_dirty_at = None;
    let pages = if visible.is_empty() { vec![tab.page_index] } else { visible.to_vec() };
    actions.push(UiAction::Reader(ReaderAction::SettleZoom { tab_id: tab.id.clone(), pages }));
}
