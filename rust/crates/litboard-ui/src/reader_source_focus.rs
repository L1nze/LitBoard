//! PDF 出处批注的滚动位置与强调描边。

use super::geometry::PageProjection;
use super::{ReaderPageRow, paint_pdf_rects};
use crate::reader_types::ReaderTabView;
use cpui::{Color, Painter};

/// 将目标批注居中，普通跳页靠顶部。
pub(crate) fn jump_scroll_y(tab: &ReaderTabView, rows: &[ReaderPageRow], page: usize, viewport_h: f32) -> f32 {
    if let Some([_, y]) = super::link_scroll(tab, rows, page, f32::from(tab.viewport_w_px)) { return y; }
    let Some(row) = rows.get(if tab.spread_two_page { page / 2 } else { page }) else { return 0.0; };
    let top = (row.top_y - 12.0).max(0.0);
    let Some(focus) = tab.source_focus.as_ref().filter(|f| f.page_index == page) else { return top; };
    let Some((_, width, height)) = row.items.iter().find(|i| i.0 == page).copied() else { return top; };
    let proj = super::marks::projection(tab, page, width, height);
    focus.rects.iter().find_map(|&r| proj.rect(r)).map_or(top, |r| {
        (row.top_y + 6.0 + r.y + r.h / 2.0 - viewport_h / 2.0).max(top)
    })
}

/// 强调当前定位的批注区域。
pub(super) fn paint_source_focus(p: &mut Painter<'_>, tab: &ReaderTabView, page: usize, projection: &PageProjection) {
    if let Some(focus) = tab.source_focus.as_ref().filter(|f| f.page_index == page) {
        paint_pdf_rects(p, &focus.rects, projection, Color::hex(0x2563eb).alpha(0.2), Some(Color::hex(0x1d4ed8)));
    }
}
