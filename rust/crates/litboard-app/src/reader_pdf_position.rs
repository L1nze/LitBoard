//! PDF 附件位置、布局和视口偏移的持久化投影。

use super::SavedReadPos;
use crate::reader_services::compute_fit_width_zoom;
use crate::state::AppState;
use litboard_ui::ReaderTabView;

impl SavedReadPos {
    /// 读取当前PDF布局及已测量的偏移。
    pub(super) fn capture_pdf(&mut self, tab: &ReaderTabView) {
        self.layout = Some(if tab.spread_two_page { "spread" } else { "single" }.into());
        self.rotation = Some(i32::from(tab.rotation_deg));
        self.scroll_top = tab.pending_scroll_to_page.is_none().then_some(tab.scroll_y);
    }
}

/// 依据旋转后的页面宽度计算缩放。
pub(crate) fn fit_pdf_width(tab: &ReaderTabView) -> u16 {
    let [x0, y0, x1, y1] = tab.page_bounds;
    let bounds = if tab.rotation_deg % 180 == 90 { [y0, x0, y1, x1] } else { tab.page_bounds };
    compute_fit_width_zoom(tab.viewport_w_px, bounds, tab.spread_two_page)
}

/// 恢复旧版布局，显式跳页优先。
pub(crate) fn restore_pdf_position(tab: &mut ReaderTabView, saved: Option<&SavedReadPos>, target: Option<usize>) {
    let last_page = tab.page_count.saturating_sub(1);
    let saved_page = saved.map_or(tab.page_index, |pos| pos.page);
    let page = target.unwrap_or(saved_page).min(last_page);
    if let Some(pos) = saved {
        tab.zoom_pct = pos.zoom.clamp(50, 300);
        tab.fit_width_applied = true;
        tab.spread_two_page = pos.layout.as_deref() == Some("spread");
        tab.rotation_deg = pos.rotation.map_or(0, |v| v.rem_euclid(360) as u16 / 90 * 90);
        tab.page_bitmaps.clear();
        tab.page_bitmap_lru.clear();
        tab.page_bitmap = None;
    }
    let scroll = saved.filter(|_| saved_page <= last_page && target.is_none()).and_then(|pos| {
        let y = pos.scroll_top.filter(|y| y.is_finite() && *y >= 0.0)?;
        if pos.legacy_pdf_scroll {
            if y == 0.0 && page > 0 { return None; }
            Some(tab.legacy_pdf_scroll(y))
        } else { Some(y) }
    });
    tab.page_index = page;
    tab.page_jump_input = (page + 1).to_string();
    tab.pending_scroll_to_page = (scroll.is_none() && (page != 0 || target.is_some())).then_some(page);
    tab.scroll_y = scroll.unwrap_or_default();
    tab.pending_pdf_scroll = scroll;
}

impl AppState {
    /// 返回活动PDF标签标识。
    pub(crate) fn active_pdf_tab(&self) -> Option<&str> {
        let id = self.view.active_tab_id.as_deref()?;
        self.view.reader_tabs.iter().any(|t| t.id == id && t.kind == "PDF").then_some(id)
    }

    /// 切换时持久化滚动并同步查找偏好。
    pub(crate) fn finish_pdf_navigation(&mut self, previous: Option<&str>) {
        let active = self.active_pdf_tab().map(str::to_owned);
        if previous == active.as_deref() { return; }
        if let Some(id) = previous { self.save_pdf_scroll(id); }
        if let Some(id) = active { self.sync_pdf_find_options(&id); }
    }

    /// 保存已经观测到的滚动，忽略未加载标签。
    pub(crate) fn save_pdf_scroll(&mut self, id: &str) {
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id && t.kind == "PDF" && t.page_count > 0) else { return };
        if tab.pdf_scroll_changed_at.take().is_some() {
            self.save_tab_position(id);
        }
    }
}
