//! PDF 视口滚动、重排锚点与位置保存节流。

use super::reader_canvas::{ReaderPageRow, build_page_rows, jump_scroll_y, link_scroll};
use crate::reader_types::{ReaderAction, ReaderTabView};
use crate::state::UiAction;
use cpui::{Rect, Response, Ui};
use std::time::Duration;

impl ReaderTabView {
    /// 将旧纸面像素偏移换算到当前页面行。
    pub fn legacy_pdf_scroll(&self, offset: f32) -> f32 {
        let (rows, _) = build_page_rows(self);
        let (mut top, gap) = (20.0, if self.spread_two_page { 16.0 } else { 14.0 });
        if offset <= top { return 0.0; }
        for row in &rows {
            let height = row.items.iter().map(|(page, _, _)| self.legacy_page_height(*page)).fold(1.0, f32::max);
            if offset <= top + height + gap {
                return row.top_y + (row.height - 36.0) * ((offset - top) / height).clamp(0.0, 1.0);
            }
            top += height + gap;
        }
        rows.last().map_or(0.0, |row| row.top_y + row.height)
    }

    /// 还原旧版纸面缩放下的单页高度。
    fn legacy_page_height(&self, page: usize) -> f32 {
        let [x0, y0, x1, y1] = self.page_bounds_list.get(page).copied().unwrap_or(self.page_bounds);
        let points = if self.rotation_deg % 180 == 90 { x1 - x0 } else { y1 - y0 };
        points as f32 * f32::from(self.zoom_pct) / 100.0
    }

    /// 重排后保留视口顶端的页内比例。
    pub fn reflow_pdf(&mut self, zoom: u16, rotation: u16, spread: bool) {
        if (self.zoom_pct, self.rotation_deg, self.spread_two_page) == (zoom, rotation, spread) { return; }
        let anchor = (self.bitmap_mode && self.scroll_y > 0.0 && self.pending_scroll_to_page.is_none())
            .then(|| scroll_anchor(&build_page_rows(self).0, self.scroll_y, self.page_index)).flatten();
        (self.zoom_pct, self.rotation_deg, self.spread_two_page) = (zoom, rotation, spread);
        if let Some((page, fraction)) = anchor {
            let (rows, _) = build_page_rows(self);
            let row = &rows[if spread { page / 2 } else { page }];
            self.scroll_y = row.top_y + row.height * fraction;
            self.pending_pdf_scroll = Some(self.scroll_y);
        }
    }
}

/// 以视口首行的页面和行内比例定位。
fn scroll_anchor(rows: &[ReaderPageRow], y: f32, current: usize) -> Option<(usize, f32)> {
    let index = rows.partition_point(|row| row.top_y <= y).saturating_sub(1);
    let row = rows.get(index)?;
    let page = if row.items.iter().any(|(page, _, _)| *page == current) { current } else { row.items.first()?.0 };
    Some((page, ((y - row.top_y) / row.height).clamp(0.0, 1.0)))
}

/// 翻页或恢复优先于用户滚动采样。
pub(super) fn sync_pdf_scroll(ui: &mut Ui<'_>, tab: &mut ReaderTabView, rect: Rect, area: &Response, rows: &[ReaderPageRow], actions: &mut Vec<UiAction>) {
    if !tab.bitmap_mode || rect.h <= 10.0 { return; }
    if ui.scroll_metrics(area).is_none() { return; }
    if tab.pdf_scroll_area != Some(area.id()) {
        tab.pdf_scroll_area = Some(area.id());
        tab.pending_pdf_scroll.get_or_insert(tab.scroll_y);
        ui.set_scroll_offset_x(area, tab.pdf_scroll_x);
    } else {
        tab.pdf_scroll_x = ui.scroll_offset_x(area);
    }
    if !prepare_page_jump(ui, tab, rect, area, rows) { return; }
    if let Some(y) = tab.pending_pdf_scroll.take() {
        let max_y = rows.last().map_or(0.0, |r| (r.top_y + r.height + 12.0 - rect.h).max(0.0));
        let y = y.clamp(0.0, max_y);
        ui.set_scroll_offset(area, y);
        update_scroll(ui, tab, y);
        ui.request_repaint_after(Duration::from_millis(1));
        return;
    }
    let navigating = actions.iter().any(|a| matches!(a,
        UiAction::Reader(ReaderAction::JumpToPage { tab_id, .. } | ReaderAction::FollowPdfLink { tab_id, .. }) if tab_id == &tab.id));
    if navigating { return; }
    update_scroll(ui, tab, ui.scroll_offset(area));
    sync_visible_page(tab, rows, rect.h, actions);
}

/// 有效页几何就绪后处理待跳转页面。
fn prepare_page_jump(ui: &mut Ui<'_>, tab: &mut ReaderTabView, rect: Rect, area: &Response, rows: &[ReaderPageRow]) -> bool {
    let Some(page) = tab.pending_scroll_to_page else { return true };
    if !tab.fit_width_applied { return false; }
    if let Some([x, _]) = link_scroll(tab, rows, page, rect.w) {
        if !tab.pdf_pages.contains_key(&page) && !tab.page_bitmaps.contains_key(&page) { return false; }
        ui.set_scroll_offset_x(area, x);
        tab.pdf_scroll_x = x;
    }
    tab.pending_scroll_to_page = None;
    tab.pending_pdf_scroll = Some(jump_scroll_y(tab, rows, page, rect.h));
    tab.pending_pdf_link = None;
    true
}

/// 滚动改变后登记防抖时间。
fn update_scroll(ui: &Ui<'_>, tab: &mut ReaderTabView, offset: f32) {
    if (tab.scroll_y - offset).abs() >= 0.5 {
        tab.scroll_y = offset;
        tab.pdf_scroll_changed_at = Some(ui.elapsed().as_secs_f64());
    }
}

/// 按视口探针同步当前页号，保留同一双页行的目标。
fn sync_visible_page(tab: &mut ReaderTabView, rows: &[ReaderPageRow], height: f32, actions: &mut Vec<UiAction>) {
    let probe = tab.scroll_y + height * 0.35;
    let Some(row) = rows.iter().find(|r| probe >= r.top_y && probe <= r.top_y + r.height + 12.0) else { return };
    if row.items.iter().any(|(page, _, _)| *page == tab.page_index) { return; }
    let Some(&(page, _, _)) = row.items.first() else { return };
    (tab.page_index, tab.page_jump_input, tab.source_focus) = (page, (page + 1).to_string(), None);
    actions.push(UiAction::Reader(ReaderAction::SyncCurrentPage { tab_id: tab.id.clone(), page_index: page }));
}

/// 滚动停稳后保存同页偏移。
pub(super) fn settle_pdf_scroll(ui: &mut Ui<'_>, tab: &ReaderTabView, actions: &mut Vec<UiAction>) {
    let Some(changed_at) = tab.pdf_scroll_changed_at else { return };
    let remaining = 0.8 - (ui.elapsed().as_secs_f64() - changed_at);
    if remaining > 0.0 {
        ui.request_repaint_after(Duration::from_secs_f64(remaining));
    } else {
        actions.push(UiAction::Reader(ReaderAction::SavePdfScroll { tab_id: tab.id.clone() }));
    }
}
