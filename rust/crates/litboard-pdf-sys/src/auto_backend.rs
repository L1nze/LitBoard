//! 自适应 PDF 后端：桌面端优先使用进程外隔离 PDFium，缺失或子进程崩溃时自动降级纯 Rust 后端。

use crate::pdfium_backend::PdfiumBackend;
use crate::types::{
    BackendInfo, PdfMetadata, RawOutlineItem, RawPageInfo, RawPdfAnnotation, RawPixmap,
    RawTextLine, WriteAnnotationsOptions, WriteAnnotationsResult,
};
use crate::worker_backend::WorkerPdfBackend;
use crate::worker_client::{PdfWorkerClient, shared_worker};
use crate::{BuiltinPdfBackend, PageLinks, PdfBackend, PdfSysError, PdfTextSource};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// 复用文档按页抽取正文，保留页码与空白页。
pub fn extract_pdf_plain_text_pages(bytes: &[u8], max_pages: usize) -> Result<Vec<String>, PdfSysError> {
    let doc = PdfTextSource::open(bytes)?;
    Ok((0..doc.page_count().min(max_pages)).map(|i| doc.read(i, false).map(|v| v.0).unwrap_or_default()).collect())
}

/// 原生 PDFium 引擎模式（进程外隔离或进程内测试）。
#[derive(Clone)]
enum NativePdfium {
    Worker(WorkerPdfBackend),
    Local(PdfiumBackend),
}

/// 当隔离进程崩溃或打开失败时维护对纯 Rust 降级句柄的映射。
#[derive(Default)]
struct FallbackMap {
    next_fallback_id: u64,
    by_primary: HashMap<u64, u64>,
    fallback_only: HashMap<u64, u64>,
}

/// 默认自动路由后端（有 `pdfium.dll` 用真 PDFium，崩溃或缺失时自动降级纯 Rust 后端）。
#[derive(Clone)]
pub struct AutoPdfBackend {
    native: Option<NativePdfium>,
    missing_reason: Option<String>,
    fallback: BuiltinPdfBackend,
    fallback_map: Arc<Mutex<FallbackMap>>,
}

impl Default for AutoPdfBackend {
    /// 创建默认自适应后端。
    fn default() -> Self {
        Self::new()
    }
}

impl AutoPdfBackend {
    /// 创建自动路由后端（启用隔离模式时通过 `--pdf-worker` 加载 PDFium）。
    pub fn new() -> Self {
        if let Some(client) = shared_worker() {
            return Self::with_worker_client(client.clone());
        }
        match PdfiumBackend::try_new() {
            Ok(p) => Self::from_native(Some(NativePdfium::Local(p)), None),
            Err(reason) => Self::from_native(None, Some(reason)),
        }
    }

    /// 使用指定隔离客户端创建自动路由后端（供桌面端与崩溃恢复测试复用）。
    pub fn with_worker_client(client: PdfWorkerClient) -> Self {
        match WorkerPdfBackend::try_new(client) {
            Ok(w) => Self::from_native(Some(NativePdfium::Worker(w)), None),
            Err(reason) => Self::from_native(None, Some(reason)),
        }
    }

    /// 组装后端状态结构。
    fn from_native(native: Option<NativePdfium>, missing_reason: Option<String>) -> Self {
        Self {
            native,
            missing_reason,
            fallback: BuiltinPdfBackend::new(),
            fallback_map: Arc::new(Mutex::new(FallbackMap { next_fallback_id: 1 << 62, ..Default::default() })),
        }
    }

    /// 返回当前是否已成功加载真实 PDFium 引擎。
    pub fn is_pdfium_active(&self) -> bool {
        self.native.is_some()
    }

    /// 尝试批量读取页面布局尺寸。
    pub fn page_sizes(&self, doc_id: u64) -> Option<Vec<[f64; 4]>> {
        if self.fallback_only_id(doc_id).is_some() {
            return None;
        }
        match self.native.as_ref()? {
            NativePdfium::Worker(w) => w.page_sizes(doc_id).ok(),
            NativePdfium::Local(p) => p.page_sizes(doc_id).ok(),
        }
    }

    /// 若缺少 `pdfium.dll`，返回面向用户的明确中文提示。
    pub fn missing_pdfium_notice(&self) -> Option<&str> {
        self.missing_reason.as_deref()
    }

    /// 查询文档是否处于纯降级模式。
    fn fallback_only_id(&self, doc_id: u64) -> Option<u64> {
        self.fallback_map.lock().unwrap_or_else(|e| e.into_inner()).fallback_only.get(&doc_id).copied()
    }

    /// 在子进程崩溃时按原字节懒打开内置纯 Rust 降级文档。
    fn ensure_fallback_doc(&self, doc_id: u64) -> Result<u64, PdfSysError> {
        if let Some(fid) = self.fallback_map.lock().unwrap_or_else(|e| e.into_inner()).by_primary.get(&doc_id).copied() {
            return Ok(fid);
        }
        let bytes = match self.native.as_ref() {
            Some(NativePdfium::Worker(w)) => w.doc_bytes(doc_id),
            _ => None,
        }.ok_or(PdfSysError::ClosedDocument(doc_id))?;
        let fid = self.fallback.open_document(&bytes)?;
        self.fallback_map.lock().unwrap_or_else(|e| e.into_inner()).by_primary.insert(doc_id, fid);
        Ok(fid)
    }

    /// 先走原生 PDFium，仅在隔离进程崩溃时透明回退纯 Rust 后端。
    fn run_with_crash_fallback<T>(
        &self,
        doc_id: u64,
        native_op: impl FnOnce(&NativePdfium) -> Result<T, PdfSysError>,
        fallback_op: impl FnOnce(&BuiltinPdfBackend, u64) -> Result<T, PdfSysError>,
    ) -> Result<T, PdfSysError> {
        if let Some(fid) = self.fallback_only_id(doc_id) {
            return fallback_op(&self.fallback, fid);
        }
        let Some(native) = self.native.as_ref() else {
            return fallback_op(&self.fallback, doc_id);
        };
        match native_op(native) {
            Err(PdfSysError::WorkerCrashed(_)) => {
                let fid = self.ensure_fallback_doc(doc_id)?;
                fallback_op(&self.fallback, fid)
            }
            other => other,
        }
    }
}

impl PdfBackend for AutoPdfBackend {
    /// 返回活动后端元信息。
    fn backend_info(&self) -> BackendInfo {
        match self.native.as_ref() {
            Some(NativePdfium::Worker(w)) => w.backend_info(),
            Some(NativePdfium::Local(p)) => p.backend_info(),
            None => self.fallback.backend_info(),
        }
    }

    /// 打开文档；隔离进程崩溃时自动回退纯 Rust 后端。
    fn open_document(&self, bytes: &[u8]) -> Result<u64, PdfSysError> {
        let res = match self.native.as_ref() {
            Some(NativePdfium::Worker(w)) => w.open_document(bytes),
            Some(NativePdfium::Local(p)) => p.open_document(bytes),
            None => return self.fallback.open_document(bytes),
        };
        match res {
            Err(PdfSysError::WorkerCrashed(_)) => {
                let fid = self.fallback.open_document(bytes)?;
                let mut map = self.fallback_map.lock().unwrap_or_else(|e| e.into_inner());
                map.next_fallback_id += 1;
                let id = map.next_fallback_id;
                map.fallback_only.insert(id, fid);
                Ok(id)
            }
            other => other,
        }
    }

    /// 关闭主句柄与可能存在的降级句柄。
    fn close_document(&self, doc_id: u64) -> Result<(), PdfSysError> {
        let mut map = self.fallback_map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(fid) = map.fallback_only.remove(&doc_id) {
            drop(map);
            return self.fallback.close_document(fid);
        }
        if let Some(fid) = map.by_primary.remove(&doc_id) {
            let _ = self.fallback.close_document(fid);
        }
        drop(map);
        match self.native.as_ref() {
            Some(NativePdfium::Worker(w)) => w.close_document(doc_id),
            Some(NativePdfium::Local(p)) => p.close_document(doc_id),
            None => self.fallback.close_document(doc_id),
        }
    }

    /// 返回文档总页数。
    fn page_count(&self, doc_id: u64) -> Result<usize, PdfSysError> {
        self.run_with_crash_fallback(doc_id, |n| match n {
            NativePdfium::Worker(w) => w.page_count(doc_id),
            NativePdfium::Local(p) => p.page_count(doc_id),
        }, |f, id| f.page_count(id))
    }

    /// 返回文档元数据。
    fn metadata(&self, doc_id: u64) -> Result<PdfMetadata, PdfSysError> {
        self.run_with_crash_fallback(doc_id, |n| match n {
            NativePdfium::Worker(w) => w.metadata(doc_id),
            NativePdfium::Local(p) => p.metadata(doc_id),
        }, |f, id| f.metadata(id))
    }

    /// 返回文档目录大纲。
    fn outline(&self, doc_id: u64) -> Result<Vec<RawOutlineItem>, PdfSysError> {
        self.run_with_crash_fallback(doc_id, |n| match n {
            NativePdfium::Worker(w) => w.outline(doc_id),
            NativePdfium::Local(p) => p.outline(doc_id),
        }, |f, id| f.outline(id))
    }

    /// 读取单页几何边界。
    fn page_info(&self, doc_id: u64, page_index: usize) -> Result<RawPageInfo, PdfSysError> {
        self.run_with_crash_fallback(doc_id, |n| match n {
            NativePdfium::Worker(w) => w.page_info(doc_id, page_index),
            NativePdfium::Local(p) => p.page_info(doc_id, page_index),
        }, |f, id| f.page_info(id, page_index))
    }

    /// 与页面位图使用同一后端并在崩溃时安全降级。
    fn page_links(&self, id: u64, page: usize) -> Result<PageLinks, PdfSysError> {
        self.run_with_crash_fallback(id, |n| match n {
            NativePdfium::Worker(w) => w.page_links(id, page),
            NativePdfium::Local(p) => p.page_links(id, page),
        }, |f, fid| f.page_links(fid, page))
    }

    /// 提取单页文本行与逐字四边形。
    fn page_text_lines(&self, doc_id: u64, page_index: usize) -> Result<Vec<RawTextLine>, PdfSysError> {
        self.run_with_crash_fallback(doc_id, |n| match n {
            NativePdfium::Worker(w) => w.page_text_lines(doc_id, page_index),
            NativePdfium::Local(p) => p.page_text_lines(doc_id, page_index),
        }, |f, id| f.page_text_lines(id, page_index))
    }

    /// 光栅化单页 RGBA 图像，子进程崩溃时自动回退内置渲染。
    fn render_page_rgba(&self, doc_id: u64, page_index: usize, scale: f64, rotation: u16) -> Result<RawPixmap, PdfSysError> {
        self.run_with_crash_fallback(doc_id, |n| match n {
            NativePdfium::Worker(w) => w.render_page_rgba(doc_id, page_index, scale, rotation),
            NativePdfium::Local(p) => p.render_page_rgba(doc_id, page_index, scale, rotation),
        }, |f, id| f.render_page_rgba(id, page_index, scale, rotation))
    }

    /// 读取文档全部内嵌批注。
    fn read_annotations(&self, doc_id: u64) -> Result<Vec<RawPdfAnnotation>, PdfSysError> {
        self.run_with_crash_fallback(doc_id, |n| match n {
            NativePdfium::Worker(w) => w.read_annotations(doc_id),
            NativePdfium::Local(p) => p.read_annotations(doc_id),
        }, |f, id| f.read_annotations(id))
    }

    /// 将批注增量写回 PDF 字节流。
    fn write_annotations(
        &self,
        bytes: &[u8],
        annotations: &[RawPdfAnnotation],
        options: WriteAnnotationsOptions,
    ) -> Result<WriteAnnotationsResult, PdfSysError> {
        self.fallback.write_annotations(bytes, annotations, options)
    }
}
