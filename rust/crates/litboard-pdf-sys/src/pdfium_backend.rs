//! 真实 PDFium（Apache-2.0）动态加载后端：高清 RGBA 光栅化、字符级 FpdfPageText Quad、大纲与批注。

#[path = "pdfium_embed.rs"]
mod pdfium_embed;

use crate::annotations::write_annotations_incremental;
use crate::parser::parse_pdf;
use crate::pdfium_extract::{
    extract_metadata, extract_outline, extract_page_text_lines, extract_pdfium_annotations,
    map_pdfium_err,
};
use crate::types::{
    BackendInfo, PdfMetadata, RawOutlineItem, RawPageInfo, RawPdfAnnotation, RawPixmap,
    RawTextLine, WriteAnnotationsOptions, WriteAnnotationsResult,
};
use crate::{PdfBackend, PdfSysError};
use pdfium_render::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// 全局共享 PDFium 动态库句柄与实际加载路径。
static PDFIUM_GLOBAL: OnceLock<Result<(Pdfium, PathBuf), String>> = OnceLock::new();

/// 返回当前平台预期的 PDFium 动态库文件名。
fn pdfium_lib_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "pdfium.dll"
    } else if cfg!(target_os = "macos") {
        "libpdfium.dylib"
    } else {
        "libpdfium.so"
    }
}

/// 探测并初始化全局 PDFium 动态库（环境变量 → 可执行目录 → `rust/vendor/pdfium` → 系统库）。
pub(crate) fn init_pdfium() -> Result<(&'static Pdfium, &'static Path), String> {
    match PDFIUM_GLOBAL.get_or_init(load_pdfium_once) {
        Ok((pdfium, path)) => Ok((pdfium, path.as_path())),
        Err(msg) => Err(msg.clone()),
    }
}

/// 查询当前 PDFium 动态库加载路径（隔离模式查子进程，缺失返回中文提示）。
pub fn pdfium_status() -> Result<PathBuf, String> {
    if let Some(status) = crate::worker_client::isolated_pdfium_status() { return status; }
    init_pdfium().map(|(_, p)| p.to_path_buf())
}

/// 优先绑定已校验的发布资源，开发版查找外部库。
fn load_pdfium_once() -> Result<(Pdfium, PathBuf), String> {
    if let Some(result) = pdfium_embed::embedded() {
        let (path, _guard) = result.map_err(|e| format!("PDFium 校验失败：{e}"))?;
        let bindings = Pdfium::bind_to_library(&path).map_err(|e| e.to_string())?;
        return Ok((Pdfium::new(bindings), path));
    }
    for path in collect_primary_pdfium_candidates() {
        if path.is_file()
            && let Ok(bindings) = Pdfium::bind_to_library(&path)
        {
            return Ok((Pdfium::new(bindings), path));
        }
    }
    for path in collect_dev_pdfium_candidates() {
        if path.is_file()
            && let Ok(bindings) = Pdfium::bind_to_library(&path)
        {
            return Ok((Pdfium::new(bindings), path));
        }
    }
    if let Ok(bindings) = Pdfium::bind_to_system_library() {
        return Ok((Pdfium::new(bindings), PathBuf::from(pdfium_lib_name())));
    }
    Err(format!(
        "缺少 {}：请将其放置于可执行文件同目录、rust/vendor/pdfium/{} 或设置 LITBOARD_PDFIUM_PATH",
        pdfium_lib_name(),
        pdfium_lib_name()
    ))
}

/// 收集优先加载的显式环境变量与同目录 `pdfium.dll` 路径。
fn collect_primary_pdfium_candidates() -> Vec<PathBuf> {
    let name = pdfium_lib_name();
    let mut out = Vec::new();
    if let Some(env_val) = std::env::var_os("LITBOARD_PDFIUM_PATH") {
        let p = PathBuf::from(env_val);
        out.push(if p.is_dir() { p.join(name) } else { p });
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        out.push(dir.join(name));
    }
    out
}

/// 收集开发期与测试期的 `vendor/pdfium` 候选路径。
fn collect_dev_pdfium_candidates() -> Vec<PathBuf> {
    let name = pdfium_lib_name();
    let mut out = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for anc in dir.ancestors().take(6) {
            out.push(anc.join("vendor").join("pdfium").join(name));
            out.push(anc.join("rust").join("vendor").join("pdfium").join(name));
        }
    }
    out.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/pdfium").join(name));
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors().take(5) {
            out.push(anc.join("vendor").join("pdfium").join(name));
            out.push(anc.join("rust").join("vendor").join("pdfium").join(name));
        }
    }
    out
}

/// 内存托管文档缓存条目（保存原始 PDF 字节与廉价元数据）。
struct PdfiumDocEntry {
    bytes: Arc<Vec<u8>>,
    page_count: usize,
    metadata: PdfMetadata,
    outline: Vec<RawOutlineItem>,
}

/// 基于 `pdfium-render` 的真实 PDFium 后端实现。
#[derive(Clone)]
pub struct PdfiumBackend {
    pdfium: &'static Pdfium,
    docs: Arc<Mutex<DocTable>>,
}

#[derive(Default)]
struct DocTable {
    next_id: u64,
    items: HashMap<u64, Arc<PdfiumDocEntry>>,
}

impl PdfiumBackend {
    /// 尝试绑定并创建 `PdfiumBackend`；缺少动态库时返回明确中文错误。
    pub fn try_new() -> Result<Self, String> {
        let (pdfium, _) = init_pdfium()?;
        Ok(Self { pdfium, docs: Arc::new(Mutex::new(DocTable::default())) })
    }

    /// 通过文档句柄读取已注册的数据。
    fn entry(&self, doc_id: u64) -> Result<Arc<PdfiumDocEntry>, PdfSysError> {
        let docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        docs.items.get(&doc_id).cloned().ok_or(PdfSysError::ClosedDocument(doc_id))
    }

    /// 一次打开文档批量获取页面显示尺寸。
    pub(crate) fn page_sizes(&self, doc_id: u64) -> Result<Vec<[f64; 4]>, PdfSysError> {
        let entry = self.entry(doc_id)?;
        self.with_doc(&entry.bytes, |doc| {
            let sizes = doc.pages().page_sizes().map_err(map_pdfium_err)?;
            Ok(sizes.into_iter().map(|r| [
                0.0, 0.0, f64::from(r.width().value).max(1.0), f64::from(r.height().value).max(1.0),
            ]).collect())
        })
    }

    /// 用 PDFium 打开内存文档执行只读回调。
    fn with_doc<T>(&self, bytes: &[u8], f: impl FnOnce(&PdfDocument<'_>) -> Result<T, PdfSysError>) -> Result<T, PdfSysError> {
        let doc = self.pdfium.load_pdf_from_byte_slice(bytes, None).map_err(map_pdfium_err)?;
        f(&doc)
    }
}

impl PdfBackend for PdfiumBackend {
    fn backend_info(&self) -> BackendInfo {
        BackendInfo { name: "pdfium-render", license: "Apache-2.0", uses_ffi: true }
    }

    fn open_document(&self, bytes: &[u8]) -> Result<u64, PdfSysError> {
        let (page_count, metadata, outline) = self.with_doc(bytes, |doc| {
            let count = doc.pages().len() as usize;
            let meta = extract_metadata(doc);
            let toc = extract_outline(doc);
            Ok((count, meta, toc))
        })?;
        let entry = Arc::new(PdfiumDocEntry {
            bytes: Arc::new(bytes.to_vec()),
            page_count,
            metadata,
            outline,
        });
        let mut guard = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        guard.next_id += 1;
        let id = guard.next_id;
        guard.items.insert(id, entry);
        Ok(id)
    }

    fn close_document(&self, doc_id: u64) -> Result<(), PdfSysError> {
        self.docs.lock().unwrap_or_else(|e| e.into_inner()).items.remove(&doc_id);
        Ok(())
    }
    /// 返回文档总页数。
    fn page_count(&self, doc_id: u64) -> Result<usize, PdfSysError> { Ok(self.entry(doc_id)?.page_count) }
    /// 返回文档元数据。
    fn metadata(&self, doc_id: u64) -> Result<PdfMetadata, PdfSysError> { Ok(self.entry(doc_id)?.metadata.clone()) }
    /// 返回文档目录大纲。
    fn outline(&self, doc_id: u64) -> Result<Vec<RawOutlineItem>, PdfSysError> { Ok(self.entry(doc_id)?.outline.clone()) }

    /// 读取页面裁剪边界及旋转角度。
    fn page_info(&self, doc_id: u64, page_index: usize) -> Result<RawPageInfo, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let idx = checked_page_idx(page_index, entry.page_count)?;
        self.with_doc(&entry.bytes, |doc| {
            let page = doc.pages().get(idx).map_err(map_pdfium_err)?;
            let (bounds, rotate) = crate::page_links::page_geometry(&page);
            Ok(RawPageInfo { bounds, rotate, transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] })
        })
    }
    /// 校验并转换页索引。
    fn page_links(&self, doc_id: u64, index: usize) -> Result<crate::PageLinks, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let idx = checked_page_idx(index, entry.page_count)?;
        self.with_doc(&entry.bytes, |doc| {
            let page = doc.pages().get(idx).map_err(map_pdfium_err)?;
            Ok(crate::page_links::native(&page, entry.page_count))
        })
    }

    fn page_text_lines(&self, doc_id: u64, page_index: usize) -> Result<Vec<RawTextLine>, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let idx = checked_page_idx(page_index, entry.page_count)?;
        self.with_doc(&entry.bytes, |doc| {
            let page = doc.pages().get(idx).map_err(map_pdfium_err)?;
            extract_page_text_lines(&page)
        })
    }

    /// 渲染页面并叠加内嵌批注。
    fn render_page_rgba(&self, doc_id: u64, page_index: usize, scale: f64, rotation: u16) -> Result<RawPixmap, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let idx = checked_page_idx(page_index, entry.page_count)?;
        self.with_doc(&entry.bytes, |doc| {
            let page = doc.pages().get(idx).map_err(map_pdfium_err)?;
            let cfg = render_config(&page, scale, rotation);
            let bmp = page.render_with_config(&cfg).map_err(map_pdfium_err)?;
            let rgba = bmp.as_rgba_bytes();
            Ok(RawPixmap { width: bmp.width() as u32, height: bmp.height() as u32, rgba })
        })
    }

    fn read_annotations(&self, doc_id: u64) -> Result<Vec<RawPdfAnnotation>, PdfSysError> {
        let entry = self.entry(doc_id)?;
        if let Ok(parsed) = parse_pdf(&entry.bytes) {
            let mut from_lit: Vec<RawPdfAnnotation> = parsed.pages.into_iter().flat_map(|p| p.annotations).collect();
            if !from_lit.is_empty() {
                return Ok(from_lit);
            }
            let _ = &mut from_lit;
        }
        self.with_doc(&entry.bytes, extract_pdfium_annotations)
    }

    fn write_annotations(
        &self,
        bytes: &[u8],
        annotations: &[RawPdfAnnotation],
        options: WriteAnnotationsOptions,
    ) -> Result<WriteAnnotationsResult, PdfSysError> {
        write_annotations_incremental(bytes, annotations, options)
    }
}

/// 计算显示方向的目标像素尺寸。
pub(crate) fn render_config(page: &PdfPage<'_>, scale: f64, rotation: u16) -> PdfRenderConfig {
    let zoom = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let turn = (rotation / 90 * 90) % 360;
    let (bw, bh) = (f64::from(page.width().value).max(1.0), f64::from(page.height().value).max(1.0));
    let (tw, th) = if turn == 90 || turn == 270 { (bh * zoom, bw * zoom) } else { (bw * zoom, bh * zoom) };
    let rot = match turn {
        90 => PdfPageRenderRotation::Degrees90,
        180 => PdfPageRenderRotation::Degrees180,
        270 => PdfPageRenderRotation::Degrees270,
        _ => PdfPageRenderRotation::None,
    };
    PdfRenderConfig::new().set_target_width((tw.round() as i32).clamp(1, 16_384))
        .set_target_height((th.round() as i32).clamp(1, 16_384)).rotate(rot, false)
        .render_annotations(true).use_lcd_text_rendering(true).clear_before_rendering(true)
}

/// 校验并转换 0 基页索引为 `PdfPageIndex`。
pub(crate) fn checked_page_idx(index: usize, total: usize) -> Result<PdfPageIndex, PdfSysError> {
    if index >= total {
        return Err(PdfSysError::PageOutOfBounds { index, total });
    }
    PdfPageIndex::try_from(index).map_err(|_| PdfSysError::PageOutOfBounds { index, total })
}
