//! PDF 链接目标在当前布局中的视口滚动位置。

use super::ReaderPageRow;
use super::marks::projection;
use crate::reader_types::ReaderTabView;

/// 定位到目标页的指定坐标或页首。
pub(crate) fn link_scroll(tab: &ReaderTabView, rows: &[ReaderPageRow], page: usize, viewport_w: f32) -> Option<[f32; 2]> {
    let (target, xy) = tab.pending_pdf_link?;
    if target != page { return None; }
    let row = rows.get(if tab.spread_two_page { page / 2 } else { page })?;
    let &(index, width, height) = row.items.iter().find(|item| item.0 == page)?;
    let proj = projection(tab, index, width, height);
    let [left, bottom, right, top] = proj.bounds;
    let [x, y] = xy;
    let [px, py] = proj.point([x.unwrap_or(left).clamp(left, right), y.unwrap_or(top).clamp(bottom, top)]);
    let (x, y) = if proj.rotation % 180 == 90 { (y, x) } else { (x, y) };
    let page_x = if row.items[0].0 == page { 0. } else { row.items[0].1 + 26. };
    let row_width = row.items.iter().map(|i| i.1 + 14.).sum::<f32>() + if row.items.len() == 2 { 12. } else { 0. };
    let offset_x = (page_x + x.map_or(0., |_| px) - 12.).clamp(0., (row_width + 24. - viewport_w).max(0.));
    let offset_y = row.top_y - 12. + y.map_or(0., |_| py);
    Some([offset_x, offset_y])
}
