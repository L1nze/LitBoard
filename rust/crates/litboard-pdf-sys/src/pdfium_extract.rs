//! PDFium 元数据、书签目录、字符级 FpdfPageText Quad 与原生批注提取辅助模块。

use crate::PdfSysError;
use crate::types::{
    PdfMetadata, RawOutlineItem, RawPdfAnnotation, RawPdfAnnotationKind, RawTextLine,
};
use pdfium_render::prelude::*;

/// 映射 `PdfiumError` 到统一 `PdfSysError`。
pub(crate) fn map_pdfium_err(err: PdfiumError) -> PdfSysError {
    let msg = err.to_string();
    if msg.to_ascii_lowercase().contains("password") {
        PdfSysError::PasswordRequired
    } else {
        PdfSysError::InvalidPdf(msg)
    }
}

/// 提取 PDF 文档元数据标题、作者、主题与关键词。
pub(crate) fn extract_metadata(doc: &PdfDocument<'_>) -> PdfMetadata {
    let meta = doc.metadata();
    let tag = |kind| meta.get(kind).map(|t| t.value().to_owned()).unwrap_or_default();
    PdfMetadata {
        title: tag(PdfDocumentMetadataTagType::Title),
        author: tag(PdfDocumentMetadataTagType::Author),
        subject: tag(PdfDocumentMetadataTagType::Subject),
        keywords: tag(PdfDocumentMetadataTagType::Keywords),
    }
}

const MAX_BOOKMARK_DEPTH: usize = 16;
const MAX_BOOKMARK_NODES: usize = 4096;

/// 递归提取 PDF 目录书签树，限制深度与总节点数防止循环书签栈溢出。
pub(crate) fn extract_outline(doc: &PdfDocument<'_>) -> Vec<RawOutlineItem> {
    let mut out = Vec::new();
    let mut budget = MAX_BOOKMARK_NODES;
    let mut cur = doc.bookmarks().root();
    while let Some(bm) = cur {
        if budget == 0 {
            break;
        }
        out.push(convert_bookmark(&bm, 0, &mut budget));
        cur = bm.next_sibling();
    }
    out
}

/// 转换单个 PDFium 书签节点及其受限子链。
fn convert_bookmark(bm: &PdfBookmark<'_>, depth: usize, budget: &mut usize) -> RawOutlineItem {
    *budget = budget.saturating_sub(1);
    let title = bm.title().unwrap_or_default();
    let page = bm
        .destination()
        .and_then(|d| d.page_index().ok())
        .and_then(|i| usize::try_from(i).ok())
        .map(|i| i + 1);
    let mut children = Vec::new();
    if depth < MAX_BOOKMARK_DEPTH {
        let mut child = bm.first_child();
        while let Some(c) = child {
            if *budget == 0 {
                break;
            }
            children.push(convert_bookmark(&c, depth + 1, budget));
            child = c.next_sibling();
        }
    }
    RawOutlineItem { title, page, children }
}

/// 从 PDFium `FpdfPageText` 逐字提取精确边界框并聚合为视觉行（保持逐字 8-float quad 不变量）。
pub(crate) fn extract_page_text_lines(page: &PdfPage<'_>) -> Result<Vec<RawTextLine>, PdfSysError> {
    let ([left, bottom, _, top], _) = crate::page_links::page_geometry(page);
    let page_h = (top - bottom).max(1.0);
    let text = page.text().map_err(map_pdfium_err)?;
    let mut lines: Vec<RawTextLine> = Vec::new();
    let mut cur_y: Option<f64> = None;
    for ch in text.chars().iter() {
        let Some(c) = ch.unicode_char() else { continue };
        if c == '\r' || c == '\n' {
            cur_y = None;
            continue;
        }
        let is_hy = ch.is_hyphen().unwrap_or(false) || matches!(c, '\u{0002}' | '\u{FFFE}' | '\u{00AD}');
        let c = if is_hy { '-' } else { c };
        if c.is_control() {
            continue;
        }
        let rect = ch.loose_bounds().or_else(|_| ch.tight_bounds()).unwrap_or(PdfRect::ZERO);
        let bbox = char_bbox(rect, left, top, page_h);
        let size = effective_char_size(&ch, bbox);
        append_char_to_lines(&mut lines, &mut cur_y, c, bbox, size, || ch.font_name());
    }
    for line in &mut lines {
        trim_line_trailing_ws(line);
    }
    lines.retain(|l| !l.text.trim().is_empty());
    Ok(lines)
}

/// 计算考虑变换矩阵缩放后的字符有效渲染字号。
fn effective_char_size(ch: &PdfPageTextChar<'_>, bbox: [f64; 4]) -> f64 {
    let scaled = f64::from(ch.scaled_font_size().value.abs());
    if scaled.is_finite() && scaled >= 1.0 { return scaled.max(6.0); }
    let unscaled = f64::from(ch.unscaled_font_size().value.abs());
    let box_h = (bbox[3] - bbox[1]).abs();
    if unscaled.is_finite() && unscaled >= 1.0 { unscaled.max(6.0) } else { box_h.max(6.0) }
}

/// 将字符框转换为裁剪区左上坐标，过滤非有限浮点避免 `clamp` 触发 panic。
fn char_bbox(rect: PdfRect, left: f64, top: f64, page_h: f64) -> [f64; 4] {
    let safe_h = if page_h.is_finite() && page_h >= 1.0 { page_h } else { 1.0 };
    let (rl, rr, rt, rb) = (
        f64::from(rect.left().value), f64::from(rect.right().value),
        f64::from(rect.top().value), f64::from(rect.bottom().value),
    );
    if !left.is_finite() || !top.is_finite() || !rl.is_finite() || !rr.is_finite() || !rt.is_finite() || !rb.is_finite() {
        return [0.0, 0.0, 0.5, 0.5];
    }
    let x0 = rl - left;
    let x1 = (rr - left).max(x0 + 0.5);
    let y0 = (top - rt).clamp(0.0, safe_h);
    let y1 = (top - rb).clamp(y0 + 0.5, safe_h + 1.0);
    [x0, y0, x1, y1]
}

/// 裁剪单行尾部空白字符并同步收缩 quads/sizes，确保跨行连字符检索准确命中。
fn trim_line_trailing_ws(line: &mut RawTextLine) {
    while line.text.chars().last().is_some_and(char::is_whitespace) {
        line.text.pop();
        if line.quads.len() >= 8 {
            line.quads.truncate(line.quads.len() - 8);
        }
        line.sizes.pop();
    }
}

/// 遇到换行、栏间空隙或横向回跳时分行，仅新行首字才读取字体名。
fn append_char_to_lines(
    lines: &mut Vec<RawTextLine>,
    cur_y: &mut Option<f64>,
    c: char,
    r: [f64; 4],
    size: f64,
    font: impl FnOnce() -> String,
) {
    let [x0, y0, x1, y1] = r;
    let cy = (y0 + y1) * 0.5;
    let adjacent = lines.last().and_then(|line| line.quads.last_chunk::<8>())
        .is_some_and(|prev| x0 - f64::from(prev[2]) <= size * 2.2 && x0 >= f64::from(prev[0]) - size * 0.5);
    if !adjacent || cur_y.is_none_or(|py| (cy - py).abs() > size * 0.65) {
        lines.push(RawTextLine { text: String::new(), quads: Vec::new(), sizes: Vec::new(), bbox: r, font: font() });
        *cur_y = Some(cy);
    }
    let line = lines.last_mut().expect("line exists");
    line.text.push(c);
    line.quads.extend_from_slice(&[x0 as f32, y0 as f32, x1 as f32, y0 as f32, x1 as f32, y1 as f32, x0 as f32, y1 as f32]);
    line.sizes.push(size as f32);
    line.bbox = [line.bbox[0].min(x0), line.bbox[1].min(y0), line.bbox[2].max(x1), line.bbox[3].max(y1)];
}

/// 从 PDFium 读取文档原生高亮/下划线/文本批注列表。
pub(crate) fn extract_pdfium_annotations(doc: &PdfDocument<'_>) -> Result<Vec<RawPdfAnnotation>, PdfSysError> {
    let mut out = Vec::new();
    for (pidx, page) in doc.pages().iter().enumerate() {
        for (aidx, ann) in page.annotations().iter().enumerate() {
            let kind = match ann.annotation_type() {
                PdfPageAnnotationType::Highlight => RawPdfAnnotationKind::Highlight,
                PdfPageAnnotationType::Underline => RawPdfAnnotationKind::Underline,
                PdfPageAnnotationType::Text | PdfPageAnnotationType::FreeText => RawPdfAnnotationKind::Note,
                PdfPageAnnotationType::Ink => RawPdfAnnotationKind::Ink,
                _ => continue,
            };
            let Ok(b) = ann.bounds() else { continue };
            let col = ann.fill_color().or_else(|_| ann.stroke_color()).unwrap_or(PdfColor::YELLOW);
            out.push(RawPdfAnnotation {
                id: format!("pdfium_p{pidx}_a{aidx}"),
                kind,
                color: format!("#{:02x}{:02x}{:02x}", col.red(), col.green(), col.blue()),
                page_index: pidx,
                rects: vec![[f64::from(b.left().value), f64::from(b.bottom().value), f64::from(b.right().value), f64::from(b.top().value)]],
                points: None,
                comment: ann.contents().unwrap_or_default(),
                author: String::new(),
            });
        }
    }
    Ok(out)
}

/// 验证同一基线的大间隔和回跳。
#[test]
fn split_across_gutters_and_backwards() {
    let (mut lines, mut y) = (Vec::new(), None);
    for (x, c) in [(42., '0'), (48., '.'), (340., '右'), (352., '栏'), (42., '左')] {
        append_char_to_lines(&mut lines, &mut y, c, [x, 40., x + 6., 52.], 12., String::new);
    }
    assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["0.", "右栏", "左"]);
}

/// 验证异常浮点字符框不会触发 `clamp` 崩溃。
#[test]
fn char_bbox_handles_non_finite_values() {
    let nan = PdfRect::new_from_values(f32::NAN, f32::NAN, f32::NAN, f32::NAN);
    assert_eq!(char_bbox(nan, 0.0, 800.0, 800.0), [0.0, 0.0, 0.5, 0.5]);
    assert_eq!(char_bbox(PdfRect::ZERO, 0.0, f64::INFINITY, f64::NAN), [0.0, 0.0, 0.5, 0.5]);
}
