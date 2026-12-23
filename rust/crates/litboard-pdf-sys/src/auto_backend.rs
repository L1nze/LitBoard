//! 自适应 PDF 后端：优先启用真实 `PdfiumBackend`，无 `pdfium.dll` 时优雅降级并显式告知缺失原因。

use crate::pdfium_backend::{PdfiumBackend, init_pdfium};
use crate::pdfium_extract::{extract_plain_pages, map_pdfium_err};
use crate::types::{
    BackendInfo, PdfMetadata, RawOutlineItem, RawPageInfo, RawPdfAnnotation, RawPixmap,
    RawTextLine, WriteAnnotationsOptions, WriteAnnotationsResult,
};
use crate::{BuiltinPdfBackend, PdfBackend, PdfSysError};

/// 单次加载 PDF 字节流并提取全部页纯文本（避免逐页重复打开与字框开销）。
pub fn extract_pdf_plain_text_pages(bytes: &[u8], max_pages: usize) -> Result<Vec<String>, PdfSysError> {
    if let Ok((pdfium, _)) = init_pdfium() {
        let doc = pdfium.load_pdf_from_byte_slice(bytes, None).map_err(map_pdfium_err)?;
        return Ok(extract_plain_pages(&doc, max_pages));
    }
    let fb = BuiltinPdfBackend::new();
    let id = fb.open_document(bytes)?;
    let count = fb.page_count(id)?.min(max_pages);
    let mut pages = Vec::with_capacity(count);
    for idx in 0..count {
        let lines = fb.page_text_lines(id, idx)?;
        pages.push(lines.into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n"));
    }
    let _ = fb.close_document(id);
    Ok(pages)
}

/// 默认自动路由后端（有 `pdfium.dll` 用真 PDFium，缺失时优雅降级不静默画黑块）。
#[derive(Clone)]
pub struct AutoPdfBackend {
    pdfium: Option<PdfiumBackend>,
    missing_reason: Option<String>,
    fallback: BuiltinPdfBackend,
}

impl Default for AutoPdfBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoPdfBackend {
    /// 创建自动路由后端（优先加载 `pdfium.dll`）。
    pub fn new() -> Self {
        match PdfiumBackend::try_new() {
            Ok(p) => Self { pdfium: Some(p), missing_reason: None, fallback: BuiltinPdfBackend::new() },
            Err(reason) => Self { pdfium: None, missing_reason: Some(reason), fallback: BuiltinPdfBackend::new() },
        }
    }

    /// 返回当前是否已成功加载真实 PDFium 引擎。
    pub fn is_pdfium_active(&self) -> bool {
        self.pdfium.is_some()
    }

    /// 尝试批量读取页面布局尺寸。
    pub fn page_sizes(&self, doc_id: u64) -> Option<Vec<[f64; 4]>> {
        self.pdfium.as_ref()?.page_sizes(doc_id).ok()
    }

    /// 若缺少 `pdfium.dll`，返回面向用户的明确中文提示。
    pub fn missing_pdfium_notice(&self) -> Option<&str> {
        self.missing_reason.as_deref()
    }
}

impl PdfBackend for AutoPdfBackend {
    fn backend_info(&self) -> BackendInfo {
        if let Some(p) = &self.pdfium { p.backend_info() } else { self.fallback.backend_info() }
    }

    fn open_document(&self, bytes: &[u8]) -> Result<u64, PdfSysError> {
        if let Some(p) = &self.pdfium { p.open_document(bytes) } else { self.fallback.open_document(bytes) }
    }

    fn close_document(&self, doc_id: u64) -> Result<(), PdfSysError> {
        if let Some(p) = &self.pdfium { p.close_document(doc_id) } else { self.fallback.close_document(doc_id) }
    }

    fn page_count(&self, doc_id: u64) -> Result<usize, PdfSysError> {
        if let Some(p) = &self.pdfium { p.page_count(doc_id) } else { self.fallback.page_count(doc_id) }
    }

    fn metadata(&self, doc_id: u64) -> Result<PdfMetadata, PdfSysError> {
        if let Some(p) = &self.pdfium { p.metadata(doc_id) } else { self.fallback.metadata(doc_id) }
    }

    fn outline(&self, doc_id: u64) -> Result<Vec<RawOutlineItem>, PdfSysError> {
        if let Some(p) = &self.pdfium { p.outline(doc_id) } else { self.fallback.outline(doc_id) }
    }

    fn page_info(&self, doc_id: u64, page_index: usize) -> Result<RawPageInfo, PdfSysError> {
        if let Some(p) = &self.pdfium { p.page_info(doc_id, page_index) } else { self.fallback.page_info(doc_id, page_index) }
    }

    fn page_text_lines(&self, doc_id: u64, page_index: usize) -> Result<Vec<RawTextLine>, PdfSysError> {
        if let Some(p) = &self.pdfium { p.page_text_lines(doc_id, page_index) } else { self.fallback.page_text_lines(doc_id, page_index) }
    }

    fn render_page_rgba(&self, doc_id: u64, page_index: usize, scale: f64, rotation: u16) -> Result<RawPixmap, PdfSysError> {
        if let Some(p) = &self.pdfium {
            p.render_page_rgba(doc_id, page_index, scale, rotation)
        } else {
            self.fallback.render_page_rgba(doc_id, page_index, scale, rotation)
        }
    }

    fn read_annotations(&self, doc_id: u64) -> Result<Vec<RawPdfAnnotation>, PdfSysError> {
        if let Some(p) = &self.pdfium { p.read_annotations(doc_id) } else { self.fallback.read_annotations(doc_id) }
    }

    fn write_annotations(
        &self,
        bytes: &[u8],
        annotations: &[RawPdfAnnotation],
        options: WriteAnnotationsOptions,
    ) -> Result<WriteAnnotationsResult, PdfSysError> {
        if let Some(p) = &self.pdfium {
            p.write_annotations(bytes, annotations, options)
        } else {
            self.fallback.write_annotations(bytes, annotations, options)
        }
    }
}
