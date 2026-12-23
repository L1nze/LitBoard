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

/// 提取 PDF 文档元数据标题与作者。
pub(crate) fn extract_metadata(doc: &PdfDocument<'_>) -> PdfMetadata {
    let meta = doc.metadata();
    let title = meta
        .get(PdfDocumentMetadataTagType::Title)
        .map(|t| t.value().to_owned())
        .unwrap_or_default();
    let author = meta
        .get(PdfDocumentMetadataTagType::Author)
        .map(|t| t.value().to_owned())
        .unwrap_or_default();
    PdfMetadata { title, author }
}

/// 递归提取 PDF 目录书签树。
pub(crate) fn extract_outline(doc: &PdfDocument<'_>) -> Vec<RawOutlineItem> {
    let mut out = Vec::new();
    let mut cur = doc.bookmarks().root();
    while let Some(bm) = cur {
        out.push(convert_bookmark(&bm));
        cur = bm.next_sibling();
    }
    out
}

/// 转换单个 PDFium 书签节点及其子链。
fn convert_bookmark(bm: &PdfBookmark<'_>) -> RawOutlineItem {
    let title = bm.title().unwrap_or_default();
    let page = bm
        .destination()
        .and_then(|d| d.page_index().ok())
        .and_then(|i| usize::try_from(i).ok())
        .map(|i| i + 1);
    let mut children = Vec::new();
    let mut child = bm.first_child();
    while let Some(c) = child {
        children.push(convert_bookmark(&c));
        child = c.next_sibling();
    }
    RawOutlineItem { title, page, children }
}

/// 从 PDFium `FpdfPageText` 逐字提取精确边界框并聚合为视觉行（保持逐字 8-float quad 不变量）。
pub(crate) fn extract_page_text_lines(page: &PdfPage<'_>) -> Result<Vec<RawTextLine>, PdfSysError> {
    let page_h = f64::from(page.height().value).max(1.0);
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
        let x0 = f64::from(rect.left().value);
        let x1 = f64::from(rect.right().value).max(x0 + 0.5);
        let y0 = (page_h - f64::from(rect.top().value)).clamp(0.0, page_h);
        let y1 = (page_h - f64::from(rect.bottom().value)).clamp(y0 + 0.5, page_h + 1.0);
        let size = f64::from(ch.unscaled_font_size().value).max(6.0);
        append_char_to_lines(&mut lines, &mut cur_y, c, [x0, y0, x1, y1], size, ch.font_name());
    }
    for line in &mut lines {
        trim_line_trailing_ws(line);
    }
    lines.retain(|l| !l.text.trim().is_empty());
    Ok(lines)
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

/// 遇到换行、栏间空隙或横向回跳时分行。
fn append_char_to_lines(
    lines: &mut Vec<RawTextLine>,
    cur_y: &mut Option<f64>,
    c: char,
    r: [f64; 4],
    size: f64,
    font: String,
) {
    let [x0, y0, x1, y1] = r;
    let cy = (y0 + y1) * 0.5;
    let adjacent = lines.last().and_then(|line| line.quads.last_chunk::<8>())
        .is_some_and(|prev| x0 - f64::from(prev[2]) <= size * 2.2 && x0 >= f64::from(prev[0]) - size * 0.5);
    if !adjacent || cur_y.is_none_or(|py| (cy - py).abs() > size * 0.65) {
        lines.push(RawTextLine { text: String::new(), quads: Vec::new(), sizes: Vec::new(), bbox: r, font });
        *cur_y = Some(cy);
    }
    let line = lines.last_mut().expect("line exists");
    line.text.push(c);
    line.quads.extend_from_slice(&[x0 as f32, y0 as f32, x1 as f32, y0 as f32, x1 as f32, y1 as f32, x0 as f32, y1 as f32]);
    line.sizes.push(size as f32);
    line.bbox = [line.bbox[0].min(x0), line.bbox[1].min(y0), line.bbox[2].max(x1), line.bbox[3].max(y1)];
}

/// 单次打开 PDF 后顺序提取各页纯文本（供全文索引后台快速建库使用）。
pub(crate) fn extract_plain_pages(doc: &PdfDocument<'_>, max_pages: usize) -> Vec<String> {
    doc.pages().iter().take(max_pages)
        .map(|page| page.text().ok().map(|t| t.all()).unwrap_or_default())
        .collect()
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
        append_char_to_lines(&mut lines, &mut y, c, [x, 40., x + 6., 52.], 12., String::new());
    }
    assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["0.", "右栏", "左"]);
}
