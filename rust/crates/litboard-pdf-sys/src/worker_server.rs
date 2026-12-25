//! 隔离 PDFium 子进程服务端：在独立进程单线程执行全部 PDFium FFI，隔离 C++ 原生崩溃。

use crate::parser::parse_pdf;
use crate::pdfium_backend::{checked_page_idx, init_pdfium, render_config};
use crate::pdfium_extract::{
    extract_metadata, extract_outline, extract_page_text_lines, extract_pdfium_annotations,
    map_pdfium_err,
};
use crate::worker_proto::{WorkerError, WorkerRequest, WorkerResponse, read_frame, write_frame};
use crate::{LinkTarget, PdfSysError, page_links, research_text};
use pdfium_render::prelude::{PdfDocument, Pdfium};
use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::PathBuf;

/// 子进程单线程文档缓存，连续页访问无需反复重解析。
struct WorkerEngine {
    pdfium: Option<(&'static Pdfium, PathBuf)>,
    next_id: u64,
    docs: HashMap<u64, Vec<u8>>,
    cached: Option<(u64, PdfDocument<'static>)>,
}

impl WorkerEngine {
    /// 创建尚未触发加载的子进程状态。
    fn new() -> Self {
        Self { pdfium: None, next_id: 0, docs: HashMap::new(), cached: None }
    }

    /// 懒加载本进程唯一 PDFium 实例。
    fn pdfium(&mut self) -> Result<(&'static Pdfium, &PathBuf), WorkerError> {
        if self.pdfium.is_none() {
            let (pdfium, path) = init_pdfium().map_err(WorkerError::Unavailable)?;
            self.pdfium = Some((pdfium, path.to_path_buf()));
        }
        let (pdfium, path) = self.pdfium.as_ref().expect("pdfium loaded");
        Ok((*pdfium, path))
    }

    /// 获取或加载当前文档句柄，避免同文档逐页重复打开。
    fn doc(&mut self, doc_id: u64) -> Result<&PdfDocument<'static>, WorkerError> {
        let hit = self.cached.as_ref().is_some_and(|(id, _)| *id == doc_id);
        if !hit {
            let bytes = self.docs.get(&doc_id).cloned().ok_or(WorkerError::ClosedDocument(doc_id))?;
            let (pdfium, _) = self.pdfium()?;
            let doc = pdfium.load_pdf_from_byte_vec(bytes, None)
                .map_err(|e| WorkerError::from_sys(map_pdfium_err(e)))?;
            self.cached = Some((doc_id, doc));
        }
        Ok(&self.cached.as_ref().expect("doc cached").1)
    }

    /// 打开新文档并缓存句柄。
    fn open(&mut self, bytes: Vec<u8>) -> Result<WorkerResponse, WorkerError> {
        let (pdfium, _) = self.pdfium()?;
        let doc = pdfium.load_pdf_from_byte_vec(bytes.clone(), None)
            .map_err(|e| WorkerError::from_sys(map_pdfium_err(e)))?;
        let page_count = doc.pages().len() as usize;
        let metadata = extract_metadata(&doc);
        let outline = extract_outline(&doc);
        self.next_id += 1;
        let doc_id = self.next_id;
        self.docs.insert(doc_id, bytes);
        self.cached = Some((doc_id, doc));
        Ok(WorkerResponse::Opened { doc_id, page_count, metadata, outline })
    }

    /// 关闭指定文档并释放缓存句柄。
    fn close(&mut self, doc_id: u64) -> WorkerResponse {
        self.docs.remove(&doc_id);
        if self.cached.as_ref().is_some_and(|(id, _)| *id == doc_id) {
            self.cached = None;
        }
        WorkerResponse::Ok
    }

    /// 批量读取页面尺寸。
    fn page_sizes(&mut self, doc_id: u64) -> Result<WorkerResponse, WorkerError> {
        let doc = self.doc(doc_id)?;
        let sizes = doc.pages().page_sizes().map_err(|e| WorkerError::from_sys(map_pdfium_err(e)))?;
        let bounds = sizes.into_iter().map(|r| {
            [0.0, 0.0, f64::from(r.width().value).max(1.0), f64::from(r.height().value).max(1.0)]
        }).collect();
        Ok(WorkerResponse::PageSizes(bounds))
    }

    /// 读取指定页几何边界或链接或文本。
    fn handle_page_op(&mut self, req: WorkerRequest) -> Result<(WorkerResponse, Vec<u8>), WorkerError> {
        match req {
            WorkerRequest::PageInfo { doc_id, page } => self.page_info(doc_id, page).map(|r| (r, Vec::new())),
            WorkerRequest::PageLinks { doc_id, page } => self.page_links(doc_id, page).map(|r| (r, Vec::new())),
            WorkerRequest::PageTextLines { doc_id, page } => self.page_text(doc_id, page).map(|r| (r, Vec::new())),
            WorkerRequest::RenderPage { doc_id, page, scale, rotation } => {
                self.render_page(doc_id, page, scale, rotation)
            }
            WorkerRequest::TextRead { doc_id, page, layout } => {
                self.text_read(doc_id, page, layout).map(|r| (r, Vec::new()))
            }
            WorkerRequest::TextLinkUris { doc_id, page } => {
                self.text_link_uris(doc_id, page).map(|r| (r, Vec::new()))
            }
            _ => Err(WorkerError::InvalidPdf("unexpected worker request".into())),
        }
    }

    /// 读取单页几何边界。
    fn page_info(&mut self, doc_id: u64, page_index: usize) -> Result<WorkerResponse, WorkerError> {
        let doc = self.doc(doc_id)?;
        let idx = checked_page_idx(page_index, doc.pages().len() as usize).map_err(WorkerError::from_sys)?;
        let page = doc.pages().get(idx).map_err(|e| WorkerError::from_sys(map_pdfium_err(e)))?;
        let (bounds, rotate) = page_links::page_geometry(&page);
        Ok(WorkerResponse::PageInfo(crate::RawPageInfo {
            bounds,
            rotate,
            transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        }))
    }

    /// 读取单页链接。
    fn page_links(&mut self, doc_id: u64, page_index: usize) -> Result<WorkerResponse, WorkerError> {
        let doc = self.doc(doc_id)?;
        let total = doc.pages().len() as usize;
        let idx = checked_page_idx(page_index, total).map_err(WorkerError::from_sys)?;
        let page = doc.pages().get(idx).map_err(|e| WorkerError::from_sys(map_pdfium_err(e)))?;
        Ok(WorkerResponse::PageLinks(page_links::native(&page, total)))
    }

    /// 读取单页字符级文本行。
    fn page_text(&mut self, doc_id: u64, page_index: usize) -> Result<WorkerResponse, WorkerError> {
        let doc = self.doc(doc_id)?;
        let idx = checked_page_idx(page_index, doc.pages().len() as usize).map_err(WorkerError::from_sys)?;
        let page = doc.pages().get(idx).map_err(|e| WorkerError::from_sys(map_pdfium_err(e)))?;
        let lines = extract_page_text_lines(&page).map_err(WorkerError::from_sys)?;
        Ok(WorkerResponse::TextLines(lines))
    }

    /// 光栅化单页并通过二进制负载返回 RGBA 像素。
    fn render_page(
        &mut self,
        doc_id: u64,
        page_index: usize,
        scale: f64,
        rotation: u16,
    ) -> Result<(WorkerResponse, Vec<u8>), WorkerError> {
        let doc = self.doc(doc_id)?;
        let idx = checked_page_idx(page_index, doc.pages().len() as usize).map_err(WorkerError::from_sys)?;
        let page = doc.pages().get(idx).map_err(|e| WorkerError::from_sys(map_pdfium_err(e)))?;
        let cfg = render_config(&page, scale, rotation);
        let bmp = page.render_with_config(&cfg).map_err(|e| WorkerError::from_sys(map_pdfium_err(e)))?;
        let resp = WorkerResponse::Pixmap { width: bmp.width() as u32, height: bmp.height() as u32 };
        Ok((resp, bmp.as_rgba_bytes()))
    }

    /// 读取全文档内嵌批注（先尝试纯 Rust 解析，再回落 PDFium）。
    fn read_annotations(&mut self, doc_id: u64) -> Result<WorkerResponse, WorkerError> {
        let bytes = self.docs.get(&doc_id).ok_or(WorkerError::ClosedDocument(doc_id))?;
        if let Ok(parsed) = parse_pdf(bytes) {
            let from_lit: Vec<_> = parsed.pages.into_iter().flat_map(|p| p.annotations).collect();
            if !from_lit.is_empty() {
                return Ok(WorkerResponse::Annotations(from_lit));
            }
        }
        let doc = self.doc(doc_id)?;
        let anns = extract_pdfium_annotations(doc).map_err(WorkerError::from_sys)?;
        Ok(WorkerResponse::Annotations(anns))
    }

    /// 读取单页调研正文及可选原始版面。
    fn text_read(&mut self, doc_id: u64, page_index: usize, layout: bool) -> Result<WorkerResponse, WorkerError> {
        let doc = self.doc(doc_id)?;
        let idx = checked_page_idx(page_index, doc.pages().len() as usize).map_err(WorkerError::from_sys)?;
        let page = doc.pages().get(idx).map_err(|e| WorkerError::from_sys(map_pdfium_err(e)))?;
        let text = research_text::native_page(&page).map_err(WorkerError::from_sys)?;
        let lines = if layout { extract_page_text_lines(&page).unwrap_or_default() } else { Vec::new() };
        Ok(WorkerResponse::TextRead { text, lines })
    }

    /// 读取单页外部网页链接 URI。
    fn text_link_uris(&mut self, doc_id: u64, page_index: usize) -> Result<WorkerResponse, WorkerError> {
        let doc = self.doc(doc_id)?;
        let total = doc.pages().len() as usize;
        if page_index >= total {
            return Ok(WorkerResponse::LinkUris(Vec::new()));
        }
        let Ok(idx) = checked_page_idx(page_index, total) else {
            return Ok(WorkerResponse::LinkUris(Vec::new()));
        };
        let Ok(page) = doc.pages().get(idx) else {
            return Ok(WorkerResponse::LinkUris(Vec::new()));
        };
        let uris = page_links::native(&page, total).links.into_iter().filter_map(|link| match link.target {
            LinkTarget::Web(uri) => Some(uri),
            LinkTarget::Page(_, _) => None,
        }).collect();
        Ok(WorkerResponse::LinkUris(uris))
    }

    /// 分发单条子进程请求。
    fn dispatch(&mut self, req: WorkerRequest, blob: Vec<u8>) -> (WorkerResponse, Vec<u8>) {
        let res = match req {
            WorkerRequest::Ping => self.pdfium().map(|(_, p)| {
                (WorkerResponse::Pong { path: p.to_string_lossy().into_owned() }, Vec::new())
            }),
            WorkerRequest::Open => self.open(blob).map(|r| (r, Vec::new())),
            WorkerRequest::Close { doc_id } => Ok((self.close(doc_id), Vec::new())),
            WorkerRequest::PageSizes { doc_id } => self.page_sizes(doc_id).map(|r| (r, Vec::new())),
            WorkerRequest::ReadAnnotations { doc_id } => self.read_annotations(doc_id).map(|r| (r, Vec::new())),
            other => self.handle_page_op(other),
        };
        res.unwrap_or_else(|err| (WorkerResponse::Err(err), Vec::new()))
    }
}

/// 在给定输入输出流上运行 PDFium 隔离服务循环（EOF 时正常退出）。
pub(crate) fn serve_worker_stream<R: Read, W: Write>(reader: R, writer: W) -> Result<(), String> {
    let mut reader = BufReader::new(reader);
    let mut writer = BufWriter::new(writer);
    let mut engine = WorkerEngine::new();
    loop {
        let (req, blob) = match read_frame::<WorkerRequest>(&mut reader) {
            Ok(frame) => frame,
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(err) => return Err(format!("pdf-worker read error: {err}")),
        };
        let (resp, out_blob) = engine.dispatch(req, blob);
        if let Err(err) = write_frame(&mut writer, &resp, &out_blob) {
            if err.kind() == io::ErrorKind::BrokenPipe {
                return Ok(());
            }
            return Err(format!("pdf-worker write error: {err}"));
        }
    }
}

/// 运行基于标准输入输出的隔离 PDFium 工作进程入口。
pub fn run_pdf_worker_stdio() -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve_worker_stream(stdin.lock(), stdout.lock())
}

/// 确保 `PdfSysError` 转换路径在仅服务端编译时保持可用。
const _: fn(PdfSysError) -> WorkerError = WorkerError::from_sys;
