//! 阅读器统一抽象层：定义 ReaderDocument、阅读位置、文本几何、位图、目录与批注契约。

#![forbid(unsafe_code)]

mod annotation;
mod geometry;
mod position;

pub use annotation::{
    AnnotationKind, AnnotationPosition, DocumentSearchHit, ReaderAnnotation, SearchFragment,
    SearchOptions, TextAnchor,
};
pub use geometry::{
    DEFAULT_MAX_CANVAS_PIXELS, PageBitmap, RenderOptions, TextGeometry, TextItem,
    compute_pixel_ratio, merge_rects,
};
pub use position::{
    EPUB_FONT_SIZES, EpubPosition, EpubTheme, FlatOutlineItem, OutlineNode, PdfPosition,
    ReadPosition, flatten_outline,
};

use thiserror::Error;

/// 阅读器文档类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReaderKind {
    /// PDF 文档。
    Pdf,
    /// EPUB 电子书。
    Epub,
}

/// 阅读器核心错误类型。
#[derive(Debug, Error)]
pub enum ReaderError {
    /// 页码或章节索引越界。
    #[error("page index {index} out of bounds (total {total})")]
    PageOutOfBounds {
        /// 请求的 0 基页索引。
        index: usize,
        /// 文档总页数或总章节数。
        total: usize,
    },
    /// 文本几何不变量被破坏。
    #[error("invalid text geometry: chars={chars}, quads_len={quads_len}")]
    InvalidTextGeometry {
        /// 文本字符数。
        chars: usize,
        /// 四边形坐标数组长度。
        quads_len: usize,
    },
    /// 位图尺寸与 RGBA 缓冲区长度不一致。
    #[error("invalid bitmap buffer: expected {expected} bytes, got {actual}")]
    InvalidBitmapBuffer {
        /// 期望字节数。
        expected: usize,
        /// 实际字节数。
        actual: usize,
    },
    /// 文档解析或读取失败。
    #[error("document parse error: {0}")]
    Parse(String),
    /// 不支持或受加密保护的文档。
    #[error("unsupported document: {0}")]
    Unsupported(String),
    /// 底层 IO 错误。
    #[error("io error: {0}")]
    Io(String),
}

/// PDF 与 EPUB 共用的统一阅读器文档 trait。
pub trait ReaderDocument {
    /// 返回文档类型。
    fn kind(&self) -> ReaderKind;

    /// 返回文档总页数或章节数。
    fn page_count(&self) -> usize;

    /// 返回文档标题。
    fn title(&self) -> &str;

    /// 返回目录大纲树。
    fn outline(&self) -> Result<Vec<OutlineNode>, ReaderError>;

    /// 提取指定 0 基页的文本几何（严格满足逐字 quad 不变量）。
    fn page_text_geometry(&self, page_index: usize) -> Result<TextGeometry, ReaderError>;

    /// 提取指定 0 基页的纯文本。
    fn page_plain_text(&self, page_index: usize) -> Result<String, ReaderError>;

    /// 将指定 0 基页光栅化为 RGBA 位图。
    fn render_page(
        &self,
        page_index: usize,
        options: RenderOptions,
    ) -> Result<PageBitmap, ReaderError>;

    /// 在文档内执行关键词搜索。
    fn search(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<Vec<DocumentSearchHit>, ReaderError>;

    /// 读取文档内嵌批注列表。
    fn annotations(&self) -> Result<Vec<ReaderAnnotation>, ReaderError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_geometry_enforces_char_quad_invariant_and_placeholders() {
        let mut geom = TextGeometry::new(0, [0.0, 0.0, 600.0, 800.0]);
        geom.push_placeholder();
        let item = TextItem::new(
            "你好",
            vec![0.0; 16],
            vec![12.0, 12.0],
            [10.0, 20.0, 34.0, 32.0],
            true,
            "SimSun",
        )
        .expect("valid item");
        geom.push_item(item).expect("valid push");
        assert_eq!(geom.items.len(), 2);
        assert!(geom.items[0].text.is_empty());
        assert_eq!(geom.items[1].text.chars().count(), 2);
        assert_eq!(geom.items[1].quads.len(), 16);
        assert!(geom.validate().is_ok());

        let bad = TextItem::new("ab", vec![0.0; 8], vec![12.0], [0.0; 4], true, "");
        assert!(matches!(bad, Err(ReaderError::InvalidTextGeometry { .. })));
    }

    #[test]
    fn annotation_fingerprint_matches_legacy_fixture_contract() {
        let ann = ReaderAnnotation {
            id: "ann_pdf_hl".to_owned(),
            kind: AnnotationKind::Highlight,
            color: "#ffd400".to_owned(),
            attachment_id: "att_pdf_1".to_owned(),
            tags: vec!["核心结论".to_owned()],
            text: "Local-first storage preserves full user control.".to_owned(),
            comment: "核对".to_owned(),
            position: AnnotationPosition {
                page_index: Some(0),
                rects: vec![[72.5, 120.0, 412.25, 136.5]],
                cfi: None,
                text_anchor: None,
                points: None,
            },
            created_at: 1700000101000,
            updated_at: 1700000102000,
            image_path: None,
            source_library_id: None,
            zotero_key: None,
            source_status: None,
        };
        assert_eq!(
            ann.fingerprint(),
            "highlight|0|73,120,412,137|Local-first storage preserves full user control."
        );
    }

    #[test]
    fn pixel_ratio_aligns_device_and_protects_canvas_cap() {
        let ratio = compute_pixel_ratio(600.0, 800.0, 2.0, None, DEFAULT_MAX_CANVAS_PIXELS);
        assert!((ratio - 2.0).abs() < 1e-6);
        let capped = compute_pixel_ratio(8000.0, 8000.0, 2.0, Some(3.0), 16_000_000);
        assert!((capped - 1.0).abs() < 1e-6);
    }
}
