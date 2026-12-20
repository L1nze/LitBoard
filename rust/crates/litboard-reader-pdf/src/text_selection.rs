//! PDF 文本层构建与基于逐字 quad 的文本选区几何计算。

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

/// 按页面坐标（MuPDF 上原点）选框提取相交字符并生成 `PdfSelection`。
pub fn select_in_rect(geom: &TextGeometry, selection_rect: [f64; 4]) -> PdfSelection {
    let norm = normalize_box(selection_rect);
    let mut fragments = Vec::new();
    for (item_idx, item) in geom.items.iter().enumerate() {
        if let Some((start, end)) = hit_char_span(item, norm) {
            fragments.push(SearchFragment {
                item_index: item_idx,
                start,
                end,
            });
        }
    }
    select_fragments(geom, &fragments)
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
