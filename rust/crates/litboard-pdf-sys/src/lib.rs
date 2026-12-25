//! PDF 后端隔离边界：定义安全 PdfBackend trait、AGPL MuPDF C ABI 接入契约与纯 Rust 内置后端。

#![forbid(unsafe_code)]

mod annot_write;
mod annotations;
mod auto_backend;
mod content;
mod dict;
mod parser;
mod page_links;
pub use page_links::{LinkTarget, PageLink, PageLinks, safe_web_url};
mod pdfium_backend;
mod pdfium_extract;
mod raster;
mod research_text;
mod text_source;
pub use text_source::PdfTextSource;
pub use research_text::research_page_text;
mod types;
mod worker_backend;
mod worker_client;
mod worker_proto;
mod worker_server;

pub use auto_backend::{AutoPdfBackend, extract_pdf_plain_text_pages};
pub use pdfium_backend::{PdfiumBackend, pdfium_status};
pub use worker_backend::WorkerPdfBackend;
pub use worker_client::{
    PdfWorkerClient, append_crash_log, crash_log_path, enable_isolated_pdfium_worker,
};
pub use worker_server::run_pdf_worker_stdio;
pub use raster::{SamplePageSpec, build_sample_pdf};
pub use types::{
    BackendInfo, PdfMetadata, RawOutlineItem, RawPageInfo, RawPdfAnnotation,
    RawPdfAnnotationKind, RawPixmap, RawTextLine, WriteAnnotationsOptions, WriteAnnotationsResult,
};

use std::sync::{Arc, Mutex};
use thiserror::Error;

/// AGPL-3.0-or-later MuPDF C ABI 接入点说明（本 crate 是唯一允许封装 FFI 的边界）。
pub const MUPDF_AGPL_ISOLATION_NOTE: &str = "AGPL-3.0-or-later MuPDF C ABI (libmupdf) 仅允许在本 crate 内经独立 feature 接入并实现 PdfBackend，上层 crate 严禁直接接触 unsafe FFI。";

/// MuPDF C ABI 接入契约描述，供构建审计与后端替换核对。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MuPdfAbiContract {
    /// 目标 C 库名。
    pub library_name: &'static str,
    /// 目标许可证标识。
    pub license: &'static str,
    /// 核心生命周期与渲染符号清单。
    pub required_symbols: &'static [&'static str],
}

/// 预留的 MuPDF C ABI 符号契约常量。
pub const MUPDF_C_ABI_CONTRACT: MuPdfAbiContract = MuPdfAbiContract {
    library_name: "libmupdf",
    license: "AGPL-3.0-or-later",
    required_symbols: &[
        "fz_new_context_imp",
        "fz_open_document_with_stream",
        "fz_count_pages",
        "fz_load_page",
        "fz_new_pixmap_from_page",
        "fz_new_stext_page_from_page",
        "pdf_create_annot",
        "pdf_save_document",
    ],
};

/// PDF 底层后端错误。
#[derive(Debug, Error)]
pub enum PdfSysError {
    /// 文件不是有效 PDF。
    #[error("invalid pdf document: {0}")]
    InvalidPdf(String),
    /// PDF 受密码加密。
    #[error("pdf requires a password")]
    PasswordRequired,
    /// 文档句柄无效或已关闭。
    #[error("pdf document handle closed: {0}")]
    ClosedDocument(u64),
    /// 页索引越界。
    #[error("page index {index} out of bounds (total {total})")]
    PageOutOfBounds {
        /// 请求的 0 基页索引。
        index: usize,
        /// 总页数。
        total: usize,
    },
    /// 写入或压缩编码失败。
    #[error("pdf write error: {0}")]
    WriteFailed(String),
    /// 隔离 PDFium 子进程异常退出，已触发自动恢复。
    #[error("pdf worker crashed: {0}")]
    WorkerCrashed(String),
}

/// 唯一 PDF 底层后端 trait（纯 Rust 内置实现与未来 MuPDF C ABI 均实现此接口）。
pub trait PdfBackend: Send + Sync {
    /// 返回当前后端元信息。
    fn backend_info(&self) -> BackendInfo;
    /// 打开内存中的 PDF 字节并返回句柄 ID。
    fn open_document(&self, bytes: &[u8]) -> Result<u64, PdfSysError>;
    /// 关闭指定句柄。
    fn close_document(&self, doc_id: u64) -> Result<(), PdfSysError>;
    /// 返回文档总页数。
    fn page_count(&self, doc_id: u64) -> Result<usize, PdfSysError>;
    /// 返回文档元数据。
    fn metadata(&self, doc_id: u64) -> Result<PdfMetadata, PdfSysError>;
    /// 读取文档目录大纲。
    fn outline(&self, doc_id: u64) -> Result<Vec<RawOutlineItem>, PdfSysError>;
    /// 读取指定 0 基页的物理边界与变换。
    fn page_info(&self, doc_id: u64, page_index: usize) -> Result<RawPageInfo, PdfSysError>;

    /// 获取单页链接及原始边界。
    fn page_links(&self, doc_id: u64, index: usize) -> Result<PageLinks, PdfSysError> {
        let info = self.page_info(doc_id, index)?;
        Ok(PageLinks { bounds: info.bounds, rotation: info.rotate, links: Vec::new() })
    }

    /// 提取指定 0 基页的视觉行与逐字 quad。
    fn page_text_lines(
        &self,
        doc_id: u64,
        page_index: usize,
    ) -> Result<Vec<RawTextLine>, PdfSysError>;

    /// 光栅化指定 0 基页为 RGBA8888 像素缓冲。
    fn render_page_rgba(
        &self,
        doc_id: u64,
        page_index: usize,
        scale: f64,
        rotation: u16,
    ) -> Result<RawPixmap, PdfSysError>;

    /// 读取文档全部内嵌批注。
    fn read_annotations(&self, doc_id: u64) -> Result<Vec<RawPdfAnnotation>, PdfSysError>;

    /// 将批注增量写回 PDF 字节流。
    fn write_annotations(
        &self,
        bytes: &[u8],
        annotations: &[RawPdfAnnotation],
        options: WriteAnnotationsOptions,
    ) -> Result<WriteAnnotationsResult, PdfSysError>;
}

/// 内存文档表状态。
#[derive(Default)]
struct DocRegistry {
    next_id: u64,
    docs: std::collections::HashMap<u64, Arc<parser::ParsedPdf>>,
}

/// 零外部依赖的纯 Rust 内置 PDF 后端。
#[derive(Clone, Default)]
pub struct BuiltinPdfBackend {
    registry: Arc<Mutex<DocRegistry>>,
}

impl BuiltinPdfBackend {
    /// 创建新的内置纯 Rust PDF 后端实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 根据句柄取出已解析文档。
    fn get_doc(&self, doc_id: u64) -> Result<Arc<parser::ParsedPdf>, PdfSysError> {
        let guard = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .docs
            .get(&doc_id)
            .cloned()
            .ok_or(PdfSysError::ClosedDocument(doc_id))
    }
}

impl PdfBackend for BuiltinPdfBackend {
    fn backend_info(&self) -> BackendInfo {
        BackendInfo {
            name: "litboard-pure-rust-pdf",
            license: "MIT",
            uses_ffi: false,
        }
    }

    fn open_document(&self, bytes: &[u8]) -> Result<u64, PdfSysError> {
        let parsed = Arc::new(parser::parse_pdf(bytes)?);
        let mut guard = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        guard.next_id += 1;
        let id = guard.next_id;
        guard.docs.insert(id, parsed);
        Ok(id)
    }

    fn close_document(&self, doc_id: u64) -> Result<(), PdfSysError> {
        let mut guard = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        guard.docs.remove(&doc_id);
        Ok(())
    }

    fn page_count(&self, doc_id: u64) -> Result<usize, PdfSysError> {
        Ok(self.get_doc(doc_id)?.pages.len())
    }

    fn metadata(&self, doc_id: u64) -> Result<PdfMetadata, PdfSysError> {
        Ok(self.get_doc(doc_id)?.metadata.clone())
    }

    fn outline(&self, doc_id: u64) -> Result<Vec<RawOutlineItem>, PdfSysError> {
        Ok(self.get_doc(doc_id)?.outline.clone())
    }

    fn page_info(&self, doc_id: u64, page_index: usize) -> Result<RawPageInfo, PdfSysError> {
        let doc = self.get_doc(doc_id)?;
        let page = doc
            .pages
            .get(page_index)
            .ok_or(PdfSysError::PageOutOfBounds {
                index: page_index,
                total: doc.pages.len(),
            })?;
        Ok(page.info.clone())
    }

    /// 从已解析页面读取本地链接。
    fn page_links(&self, doc_id: u64, index: usize) -> Result<PageLinks, PdfSysError> {
        let doc = self.get_doc(doc_id)?;
        page_links::builtin(&doc, index).ok_or(PdfSysError::PageOutOfBounds { index, total: doc.pages.len() })
    }

    /// 提取当前页文字。
    fn page_text_lines(
        &self,
        doc_id: u64,
        page_index: usize,
    ) -> Result<Vec<RawTextLine>, PdfSysError> {
        let doc = self.get_doc(doc_id)?;
        let page = doc
            .pages
            .get(page_index)
            .ok_or(PdfSysError::PageOutOfBounds {
                index: page_index,
                total: doc.pages.len(),
            })?;
        Ok(content::extract_page_lines(&page.content_stream, page.info.bounds))
    }

    fn render_page_rgba(
        &self,
        doc_id: u64,
        page_index: usize,
        scale: f64,
        rotation: u16,
    ) -> Result<RawPixmap, PdfSysError> {
        let doc = self.get_doc(doc_id)?;
        let page = doc
            .pages
            .get(page_index)
            .ok_or(PdfSysError::PageOutOfBounds {
                index: page_index,
                total: doc.pages.len(),
            })?;
        let lines = content::extract_page_lines(&page.content_stream, page.info.bounds);
        Ok(raster::render_page_rgba(
            &page.info,
            &lines,
            &page.annotations,
            scale,
            rotation,
        ))
    }

    fn read_annotations(&self, doc_id: u64) -> Result<Vec<RawPdfAnnotation>, PdfSysError> {
        let doc = self.get_doc(doc_id)?;
        let mut out = Vec::new();
        for page in &doc.pages {
            out.extend(page.annotations.iter().cloned());
        }
        Ok(out)
    }

    fn write_annotations(
        &self,
        bytes: &[u8],
        annotations: &[RawPdfAnnotation],
        options: WriteAnnotationsOptions,
    ) -> Result<WriteAnnotationsResult, PdfSysError> {
        annotations::write_annotations_incremental(bytes, annotations, options)
    }
}
