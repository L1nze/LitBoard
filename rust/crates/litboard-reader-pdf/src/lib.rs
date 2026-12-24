//! PDF 阅读器引擎：实现页面光栅化、位图缓存、文本层选择、搜索、批注写回与多页 PNG 导出。

#![forbid(unsafe_code)]

pub use litboard_pdf_sys::PdfTextSource;
#[path = "writeback.rs"]
mod writeback;
mod annotations;
mod export;
mod outline;
mod search;
mod text_selection;
mod viewport;

pub use annotations::{
    AnnotationWriteSummary, merge_annotations_by_fingerprint, write_annotations_to_pdf,
};
pub use export::{PngExportItem, PngPageImage, encode_rgba_to_png, render_page_to_png, render_pages_to_png};
pub use outline::OutlineItem;
pub use search::{PageSearchIndex, build_page_search_index, fold_search_text, run_page_search};
pub use text_selection::{PdfSelection, select_between_points, select_fragments, select_in_rect};
pub use viewport::{BitmapCacheKey, BitmapLru, PdfViewport};

use litboard_pdf_sys::{AutoPdfBackend, BackendInfo, PdfBackend, PdfSysError, RawOutlineItem};
use litboard_reader_core::{
    DocumentSearchHit, OutlineNode, PageBitmap, ReaderAnnotation, ReaderDocument, ReaderError,
    ReaderKind, RenderOptions, SearchOptions, TextGeometry, compute_pixel_ratio,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// 共享 PDF 句柄与文档缓存。
#[derive(Clone)]
pub struct PdfDocument<B: PdfBackend = AutoPdfBackend> {
    backend: Arc<B>,
    handle: Arc<DocumentHandle<B>>,
    page_count: usize,
    title: String,
    fingerprint: String,
    source_bytes: Arc<[u8]>,
    bitmap_cache: Arc<Mutex<BitmapLru>>,
    geometry_cache: Arc<Mutex<HashMap<usize, Arc<TextGeometry>>>>,
}

struct DocumentHandle<B: PdfBackend> {
    backend: Arc<B>,
    id: u64,
}

impl PdfDocument<AutoPdfBackend> {
    /// 使用默认自适应后端打开 PDF 字节流（优先真 PDFium，无 DLL 时优雅降级）。
    pub fn open(bytes: &[u8]) -> Result<Self, ReaderError> {
        Self::open_with_backend(bytes, Arc::new(AutoPdfBackend::new()))
    }

    /// 若当前因缺少 `pdfium.dll` 降级运行，返回明确中文提示文案。
    pub fn missing_pdfium_notice(&self) -> Option<&str> {
        self.backend.missing_pdfium_notice()
    }
}

impl<B: PdfBackend> PdfDocument<B> {
    /// 打开文档并冻结原始字节。
    pub fn open_with_backend(bytes: &[u8], backend: Arc<B>) -> Result<Self, ReaderError> {
        let doc_id = backend.open_document(bytes).map_err(map_sys_err)?;
        let handle = Arc::new(DocumentHandle { backend: Arc::clone(&backend), id: doc_id });
        let page_count = backend.page_count(doc_id).map_err(map_sys_err)?;
        let meta = backend.metadata(doc_id).map_err(map_sys_err)?;
        Ok(Self {
            backend,
            handle,
            page_count,
            title: meta.title,
            fingerprint: sha256_hex(bytes),
            source_bytes: Arc::from(bytes),
            bitmap_cache: Arc::default(),
            geometry_cache: Arc::default(),
        })
    }

    /// 读取或缓存指定 0 基页的字符级 `TextGeometry`（避免划词拖拽反复跨 FFI 解析）。
    pub fn cached_page_text_geometry(&self, page_index: usize) -> Result<Arc<TextGeometry>, ReaderError> {
        if let Some(hit) = self.geometry_cache.lock().unwrap_or_else(|e| e.into_inner()).get(&page_index).cloned() {
            return Ok(hit);
        }
        let geom = Arc::new(self.page_text_geometry(page_index)?);
        let mut cache = self.geometry_cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= 16 { cache.clear(); }
        cache.insert(page_index, Arc::clone(&geom));
        Ok(geom)
    }

    /// 返回底层 PDF 引擎元信息（如 `pdfium-render`）。
    pub fn backend_info(&self) -> BackendInfo { self.backend.backend_info() }

    /// 返回 PDF 原始字节的 SHA-256 十六进制指纹。
    pub fn fingerprint(&self) -> &str { &self.fingerprint }

    /// 共享后台渲染所需的原始字节。
    pub fn source_bytes(&self) -> Arc<[u8]> { Arc::clone(&self.source_bytes) }

    /// 返回本页默认匹配矩形。
    pub fn search_page_rects(&self, page_index: usize, query: &str) -> Result<Vec<[f64; 4]>, ReaderError> {
        self.search_page_rects_with(page_index, query, SearchOptions::default())
    }

    /// 复用页面坐标生成查找高亮。
    pub fn search_page_rects_with(&self, page_index: usize, query: &str, options: SearchOptions) -> Result<Vec<[f64; 4]>, ReaderError> {
        if query.trim().is_empty() { return Ok(Vec::new()); }
        let geom = self.cached_page_text_geometry(page_index)?;
        let idx = build_page_search_index(&geom.items);
        let hits = run_page_search(&idx, query, options);
        let mut rects = Vec::new();
        for hit in hits {
            rects.extend(select_fragments(&geom, &hit.fragments).pdf_rects);
        }
        Ok(rects)
    }

    /// 返回指定 0 基页的逻辑视口。
    pub fn viewport(&self, page_index: usize, scale: f64, rotation: u16) -> Result<PdfViewport, ReaderError> {
        let info = self.backend.page_info(self.handle.id, page_index).map_err(map_sys_err)?;
        Ok(PdfViewport::from_raw(&info, scale, rotation))
    }

    /// 清空页位图 LRU 缓存（缩放、旋转或 DPI 变更时调用）。
    pub fn clear_bitmap_cache(&self) {
        self.bitmap_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// 返回当前已缓存的位图条目数。
    pub fn cached_bitmap_count(&self) -> usize {
        self.bitmap_cache.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// 统计指定 0 基页的非空白字符数（扫描件检测轻量接口）。
    pub fn page_non_whitespace_len(&self, page_index: usize) -> Result<usize, ReaderError> {
        Ok(self.page_plain_text(page_index)?.chars().filter(|c| !c.is_whitespace()).count())
    }

    /// 将批注增量写回当前 PDF 并返回新字节流与统计摘要。
    pub fn write_annotations(
        &self,
        annotations: &[ReaderAnnotation],
        skip_ink_and_snapshot: bool,
    ) -> Result<AnnotationWriteSummary, ReaderError> {
        write_annotations_to_pdf(
            self.backend.as_ref(),
            &self.source_bytes,
            annotations,
            skip_ink_and_snapshot,
        )
    }

    /// 提取扁平结构化大纲条目（统一归一化为 0 基目标页与层级深度）。
    pub fn outline_items(&self) -> Vec<OutlineItem> {
        let nodes = self.outline().unwrap_or_default();
        let one_based = self.backend_info().name.contains("pdfium");
        outline::flatten_outline_items(&nodes, one_based, self.page_count)
    }

    /// 渲染指定 0 基页的低分辨率缩略图（默认适配约 120px 宽侧栏）。
    pub fn render_thumbnail(&self, page_index: usize, max_width_px: u32) -> Result<PageBitmap, ReaderError> {
        outline::render_thumbnail_bitmap(self, page_index, max_width_px)
    }

    /// 导出单个 1 基页为 PNG（对齐 `renderPageToPng`）。
    pub fn export_page_png(&self, page_number: usize, scale: f64) -> Result<PngPageImage, ReaderError> {
        render_page_to_png(self, page_number, scale)
    }

    /// 批量导出多个 1 基页为 PNG（对齐 `renderPagesToPng`，单页失败不拖垮整批）。
    pub fn export_pages_png(&self, pages: &[usize], scale: f64) -> Vec<PngExportItem> {
        render_pages_to_png(self, pages, scale)
    }
}

impl<B: PdfBackend> Drop for DocumentHandle<B> {
    /// 最后一个使用者释放底层句柄。
    fn drop(&mut self) {
        let _ = self.backend.close_document(self.id);
    }
}

impl<B: PdfBackend> ReaderDocument for PdfDocument<B> {
    fn kind(&self) -> ReaderKind {
        ReaderKind::Pdf
    }

    fn page_count(&self) -> usize {
        self.page_count
    }

    fn title(&self) -> &str {
        &self.title
    }

    /// 获取共享文档大纲。
    fn outline(&self) -> Result<Vec<OutlineNode>, ReaderError> {
        let raw = self.backend.outline(self.handle.id).map_err(map_sys_err)?;
        Ok(raw.into_iter().map(convert_outline).collect())
    }

    /// 提取指定页的文字与坐标。
    fn page_text_geometry(&self, page_index: usize) -> Result<TextGeometry, ReaderError> {
        let info = self
            .backend
            .page_info(self.handle.id, page_index)
            .map_err(map_sys_err)?;
        let lines = self
            .backend
            .page_text_lines(self.handle.id, page_index)
            .map_err(map_sys_err)?;
        text_selection::geometry_from_raw(page_index, info.bounds, lines)
    }

    fn page_plain_text(&self, page_index: usize) -> Result<String, ReaderError> {
        Ok(self.page_text_geometry(page_index)?.plain_text())
    }

    /// 命中缓存或渲染共享文档页面。
    fn render_page(&self, page_index: usize, options: RenderOptions) -> Result<PageBitmap, ReaderError> {
        let info = self.backend.page_info(self.handle.id, page_index).map_err(map_sys_err)?;
        let vp = PdfViewport::from_raw(&info, options.scale, options.rotation);
        let ratio = compute_pixel_ratio(
            vp.width, vp.height, options.device_pixel_ratio, options.requested_pixel_ratio, options.max_canvas_pixels,
        );
        let key = BitmapCacheKey::new(
            page_index, (vp.width * ratio).round().max(1.0) as u32, (vp.height * ratio).round().max(1.0) as u32, vp.rotation,
        );
        if let Some(hit) = self.bitmap_cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(hit);
        }
        let pix = self.backend.render_page_rgba(self.handle.id, page_index, options.scale * ratio, options.rotation).map_err(map_sys_err)?;
        let bitmap = PageBitmap::new(pix.width, pix.height, pix.rgba, ratio, vp.rotation)?;
        self.bitmap_cache.lock().unwrap_or_else(|e| e.into_inner()).put(key, bitmap.clone());
        Ok(bitmap)
    }

    fn search(&self, query: &str, options: SearchOptions) -> Result<Vec<DocumentSearchHit>, ReaderError> {
        let mut hits = Vec::new();
        for page_index in 0..self.page_count {
            if hits.len() >= options.limit { break; }
            let geom = self.page_text_geometry(page_index)?;
            let idx = build_page_search_index(&geom.items);
            for m in run_page_search(&idx, query, options) {
                if hits.len() >= options.limit { break; }
                hits.push(DocumentSearchHit {
                    page_index, page: page_index + 1, count: 1, excerpt: m.text.clone(),
                    text: m.text, fragments: m.fragments, cfi: None, text_anchor: None,
                });
            }
        }
        Ok(hits)
    }

    /// 读取文档批注。
    fn annotations(&self) -> Result<Vec<ReaderAnnotation>, ReaderError> {
        let raw = self
            .backend
            .read_annotations(self.handle.id)
            .map_err(map_sys_err)?;
        Ok(raw.into_iter().map(annotations::raw_to_reader).collect())
    }
}

/// 映射底层 `PdfSysError` 为统一 `ReaderError`。
pub(crate) fn map_sys_err(err: PdfSysError) -> ReaderError {
    match err {
        PdfSysError::PageOutOfBounds { index, total } => {
            ReaderError::PageOutOfBounds { index, total }
        }
        PdfSysError::PasswordRequired => ReaderError::Unsupported("PDF requires a password".to_owned()),
        other => ReaderError::Parse(other.to_string()),
    }
}

/// 递归转换目录大纲节点。
fn convert_outline(raw: RawOutlineItem) -> OutlineNode {
    OutlineNode {
        title: raw.title,
        page: raw.page,
        href: String::new(),
        children: raw.children.into_iter().map(convert_outline).collect(),
    }
}

/// 计算字节切片的 SHA-256 十六进制字符串。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}
