//! PDF 文本层构建与基于逐字 quad 的文本选区几何计算。

#[path = "reading_order.rs"]
mod reading_order;
use litboard_pdf_sys::RawTextLine;
use litboard_reader_core::{
    ReaderError, SearchFragment, TextGeometry, TextItem, merge_rects,
};

/// 文本选区计算结果（包含文本内容、选区片段与 PDF 坐标矩形）。
#[derive(Debug, Clone, PartialEq)]
pub struct PdfSelection {
    /// 0 基页索引。
    pub page_index: usize,
    /// 选中纯文本。
    pub text: String,
    /// 选中的文本项片段列表。
    pub fragments: Vec<SearchFragment>,
    /// 合并后的 PDF 坐标矩形列表 `[x0, y0, x1, y1]`。
    pub pdf_rects: Vec<[f64; 4]>,
}

/// 将底层原始视觉行转换为严格满足 quad 不变量的 `TextGeometry`。
pub(crate) fn geometry_from_raw(
    page_index: usize,
    bounds: [f64; 4],
    lines: Vec<RawTextLine>,
) -> Result<TextGeometry, ReaderError> {
    let mut geom = TextGeometry::new(page_index, bounds);
    for line in lines {
        if line.text.trim().is_empty() {
            continue;
        }
        let item = TextItem::new(
            line.text,
            line.quads,
            line.sizes,
            line.bbox,
            true,
            line.font,
        )?;
        geom.push_item(item)?;
    }
    geom.validate()?;
    Ok(geom)
}

/// 按阅读顺序返回选框中的字符。
pub fn select_in_rect(geom: &TextGeometry, selection_rect: [f64; 4]) -> PdfSelection {
    let norm = normalize_box(selection_rect);
    let mut fragments = Vec::new();
    for item_idx in reading_order::indices(geom) {
        if let Some((start, end)) = hit_char_span(&geom.items[item_idx], norm) {
            fragments.push(SearchFragment { item_index: item_idx, start, end });
        }
    }
    select_fragments(geom, &fragments)
}

/// 按分栏顺序双向选取两点间的字符。
pub fn select_between_points(geom: &TextGeometry, start_pt: [f64; 2], end_pt: [f64; 2]) -> PdfSelection {
    let (Some(mut a), Some(mut b)) = (nearest_char_pos(geom, start_pt), nearest_char_pos(geom, end_pt)) else {
        return select_fragments(geom, &[]);
    };
    let order = reading_order::indices(geom);
    let pos = |idx| order.iter().position(|&i| i == idx).expect("字符所在行");
    let (mut start, mut end) = (pos(a.0), pos(b.0));
    if (start, a.1) > (end, b.1) {
        std::mem::swap(&mut a, &mut b);
        std::mem::swap(&mut start, &mut end);
    }
    let fragments: Vec<_> = order[start..=end].iter().map(|&idx| SearchFragment {
        item_index: idx,
        start: if idx == a.0 { a.1 } else { 0 },
        end: if idx == b.0 { b.1 + 1 } else { geom.items[idx].quads.len() / 8 },
    }).collect();
    select_fragments(geom, &fragments)
}

/// 在页面文本流中定位距离给定坐标最近的字符位置 `(item_index, char_index)`。
fn nearest_char_pos(geom: &TextGeometry, pt: [f64; 2]) -> Option<(usize, usize)> {
    let (px, py) = (pt[0], pt[1]);
    let mut best: Option<((usize, usize), f64)> = None;
    for (item_idx, item) in geom.items.iter().enumerate() {
        let chars = item.text.chars().count();
        if chars == 0 || item.quads.len() != chars * 8 { continue; }
        let b = item.bbox;
        if let Some((_, best_d)) = best {
            let dy_line = (b[1] - py).max(0.0).max(py - b[3]);
            if (dy_line * 3.0).powi(2) > best_d { continue; }
        }
        for c_idx in 0..chars {
            let o = c_idx * 8;
            let (x0, y0, x1, y1) = (
                f64::from(item.quads[o].min(item.quads[o + 6])),
                f64::from(item.quads[o + 1].min(item.quads[o + 3])),
                f64::from(item.quads[o + 2].max(item.quads[o + 4])),
                f64::from(item.quads[o + 5].max(item.quads[o + 7])),
            );
            let dx = (x0 - px).max(0.0).max(px - x1);
            let dy = (y0 - py).max(0.0).max(py - y1);
            let dist = dx * dx + (dy * 3.0) * (dy * 3.0);
            if best.is_none_or(|(_, d)| dist < d) {
                best = Some(((item_idx, c_idx), dist));
                if dist == 0.0 { return Some((item_idx, c_idx)); }
            }
        }
    }
    best.map(|(pos, _)| pos)
}

/// 按给定文本项片段列表提取文本与合并后的 PDF 坐标矩形。
pub fn select_fragments(geom: &TextGeometry, fragments: &[SearchFragment]) -> PdfSelection {
    let mut text = String::new();
    let mut mu_rects = Vec::new();
    let mut valid_frags = Vec::new();
    for (pos, frag) in fragments.iter().enumerate() {
        let Some(item) = geom.items.get(frag.item_index) else {
            continue;
        };
        let slice = slice_chars(&item.text, frag.start, frag.end);
        if slice.is_empty() {
            continue;
        }
        if pos > 0 && !text.is_empty() {
            let prev_eol = geom
                .items
                .get(fragments[pos - 1].item_index)
                .is_some_and(|it| it.has_eol);
            text.push(if prev_eol { '\n' } else { ' ' });
        }
        text.push_str(&slice);
        if let Some(rect) = item.fragment_rect(frag.start, frag.end) {
            mu_rects.push(rect);
        }
        valid_frags.push(frag.clone());
    }
    let merged = merge_rects(&mu_rects);
    let page_h = (geom.bounds[3] - geom.bounds[1]).max(1.0);
    let pdf_rects = merged
        .into_iter()
        .map(|r| {
            [
                r[0] + geom.bounds[0],
                geom.bounds[1] + (page_h - r[3]),
                r[2] + geom.bounds[0],
                geom.bounds[1] + (page_h - r[1]),
            ]
        })
        .collect();
    PdfSelection {
        page_index: geom.page_index,
        text,
        fragments: valid_frags,
        pdf_rects,
    }
}

/// 找出单个 `TextItem` 中中心落入选框的连续字符区间。
fn hit_char_span(item: &TextItem, rect: [f64; 4]) -> Option<(usize, usize)> {
    let chars = item.text.chars().count();
    if chars == 0 || item.quads.len() != chars * 8 {
        return None;
    }
    let mut first: Option<usize> = None;
    let mut last = 0usize;
    for idx in 0..chars {
        let o = idx * 8;
        let cx = f64::from(item.quads[o] + item.quads[o + 2]) * 0.5;
        let cy = f64::from(item.quads[o + 1] + item.quads[o + 5]) * 0.5;
        if cx >= rect[0] && cx <= rect[2] && cy >= rect[1] && cy <= rect[3] {
            if first.is_none() {
                first = Some(idx);
            }
            last = idx + 1;
        }
    }
    first.map(|start| (start, last))
}

/// 按字符偏移切分 UTF-8 字符串。
fn slice_chars(s: &str, start: usize, end: usize) -> String {
    s.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

/// 规范化矩形使 `x0 <= x1, y0 <= y1`。
fn normalize_box(r: [f64; 4]) -> [f64; 4] {
    [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]
}
