//! 一次打开、逐页读取。桌面端经隔离进程调用 PDFium，崩溃或缺失时自动回退纯 Rust 解析。

use crate::pdfium_backend::init_pdfium;
use crate::pdfium_extract::{extract_metadata, extract_page_text_lines, map_pdfium_err};
use crate::worker_client::{PdfWorkerClient, shared_worker};
use crate::worker_proto::{WorkerRequest, WorkerResponse};
use crate::{BuiltinPdfBackend, LinkTarget, PdfBackend, PdfMetadata, PdfSysError, RawTextLine, page_links, research_text};
use pdfium_render::prelude::{PdfDocument, PdfPage, PdfPageIndex};
use std::borrow::Cow;
use std::cell::RefCell;

struct RemoteTextDoc<'a> {
    client: PdfWorkerClient,
    bytes: Cow<'a, [u8]>,
    metadata: PdfMetadata,
    remote: RefCell<Option<(u64, u64)>>,
    fallback: RefCell<Option<(BuiltinPdfBackend, u64)>>,
}

enum Engine<'a> {
    Worker(Box<RemoteTextDoc<'a>>),
    Native(Box<PdfDocument<'a>>),
    Builtin(BuiltinPdfBackend, u64),
}

/// 只读正文文档，在发起解析的线程中使用。
pub struct PdfTextSource<'a> {
    engine: Engine<'a>,
    count: usize,
    recent: RefCell<Option<(usize, String)>>,
}

impl Drop for RemoteTextDoc<'_> {
    /// 销毁正文文档时尽力释放子进程句柄，不拉起已退出的进程。
    fn drop(&mut self) {
        if let Some((epoch, doc_id)) = self.remote.borrow_mut().take() {
            self.client.close_best_effort(epoch, doc_id);
        }
    }
}

impl<'a> RemoteTextDoc<'a> {
    /// 仅在子进程同代次时复用句柄，重启后按原字节重建。
    fn ensure_remote(&self) -> Result<u64, PdfSysError> {
        let current = self.client.generation();
        if let Some((epoch, id)) = *self.remote.borrow()
            && epoch == current
        {
            return Ok(id);
        }
        let (resp, _, epoch) = self.client.call("text_reopen", &WorkerRequest::Open, &self.bytes)?;
        match resp {
            WorkerResponse::Opened { doc_id, .. } => {
                *self.remote.borrow_mut() = Some((epoch, doc_id));
                Ok(doc_id)
            }
            WorkerResponse::Err(err) => Err(err.into_sys()),
            _ => Err(PdfSysError::InvalidPdf("unexpected worker reopen response".into())),
        }
    }

    /// 隔离进程崩溃时懒初始化纯 Rust 降级句柄。
    fn with_fallback<T>(&self, f: impl FnOnce(&BuiltinPdfBackend, u64) -> Result<T, PdfSysError>) -> Result<T, PdfSysError> {
        let mut slot = self.fallback.borrow_mut();
        if slot.is_none() {
            let backend = BuiltinPdfBackend::new();
            let id = backend.open_document(&self.bytes)?;
            *slot = Some((backend, id));
        }
        let (backend, id) = slot.as_ref().expect("fallback initialized");
        f(backend, *id)
    }
}

impl PdfTextSource<'static> {
    /// 转交文件缓冲区，长文精读无需再复制整个文件。
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, PdfSysError> {
        if let Some(client) = shared_worker() {
            return Self::open_with_worker(client.clone(), Cow::Owned(bytes));
        }
        if let Ok((pdfium, _)) = init_pdfium() {
            let doc = pdfium.load_pdf_from_byte_vec(bytes, None).map_err(map_pdfium_err)?;
            return Ok(Self::native(doc));
        }
        Self::fallback(&bytes)
    }
}

impl<'a> PdfTextSource<'a> {
    /// 借用已有缓冲区，不创建渲染缓存或书签树。
    pub fn open(bytes: &'a [u8]) -> Result<Self, PdfSysError> {
        if let Some(client) = shared_worker() {
            return Self::open_with_worker(client.clone(), Cow::Borrowed(bytes));
        }
        if let Ok((pdfium, _)) = init_pdfium() {
            let doc = pdfium.load_pdf_from_byte_slice(bytes, None).map_err(map_pdfium_err)?;
            return Ok(Self::native(doc));
        }
        Self::fallback(bytes)
    }

    /// 通过指定隔离进程打开正文文档（崩溃或缺少 PDFium 时自动回退内置解析）。
    pub fn open_with_worker(client: PdfWorkerClient, bytes: Cow<'a, [u8]>) -> Result<Self, PdfSysError> {
        match client.call("text_open", &WorkerRequest::Open, &bytes) {
            Ok((WorkerResponse::Opened { doc_id, page_count, metadata, .. }, _, epoch)) => {
                let remote = RemoteTextDoc {
                    client,
                    bytes,
                    metadata,
                    remote: RefCell::new(Some((epoch, doc_id))),
                    fallback: RefCell::new(None),
                };
                Ok(Self { count: page_count, engine: Engine::Worker(Box::new(remote)), recent: Default::default() })
            }
            Ok((WorkerResponse::Err(crate::worker_proto::WorkerError::Unavailable(_)), _, _))
            | Err(PdfSysError::WorkerCrashed(_)) => Self::fallback(&bytes),
            Ok((WorkerResponse::Err(err), _, _)) => Err(err.into_sys()),
            Ok(_) => Self::fallback(&bytes),
            Err(err) => Err(err),
        }
    }

    /// 记录页数后复用同一文档。
    fn native(doc: PdfDocument<'a>) -> Self {
        Self { count: doc.pages().len() as usize, engine: Engine::Native(Box::new(doc)), recent: Default::default() }
    }

    /// 无 PDFium 时使用原有轻量解析器。
    fn fallback(bytes: &[u8]) -> Result<Self, PdfSysError> {
        let backend = BuiltinPdfBackend::new();
        let id = backend.open_document(bytes)?;
        let count = backend.page_count(id)?;
        Ok(Self { count, engine: Engine::Builtin(backend, id), recent: Default::default() })
    }

    /// 文档页数包含无文字层的页面。
    pub fn page_count(&self) -> usize {
        self.count
    }

    /// 读取正式元数据，不从正文猜测字段。
    pub fn metadata(&self) -> Result<PdfMetadata, PdfSysError> {
        match &self.engine {
            Engine::Worker(remote) => Ok(remote.metadata.clone()),
            Engine::Native(doc) => Ok(extract_metadata(doc)),
            Engine::Builtin(backend, id) => backend.metadata(*id),
        }
    }

    /// 仅保留最近一页，避免校验续读位置后重复抽字。
    pub fn page_text(&self, index: usize) -> Result<String, PdfSysError> {
        if let Some((i, t)) = self.recent.borrow().as_ref()
            && *i == index
        {
            return Ok(t.clone());
        }
        let text = self.read(index, false)?.0;
        if text.len() <= 256 * 1024 {
            *self.recent.borrow_mut() = Some((index, text.clone()));
        }
        Ok(text)
    }

    /// 重导已索引的同一 PDF 时只校对前几页元数据。
    pub fn layout_only(&self, index: usize) -> Result<Vec<RawTextLine>, PdfSysError> {
        if index >= self.count {
            return Err(PdfSysError::PageOutOfBounds { index, total: self.count });
        }
        match &self.engine {
            Engine::Worker(remote) => worker_layout_only(remote, index),
            Engine::Native(doc) => {
                let i = PdfPageIndex::try_from(index).map_err(|_| PdfSysError::PageOutOfBounds { index, total: self.count })?;
                let page = doc.pages().get(i).map_err(map_pdfium_err)?;
                extract_page_text_lines(&page)
            }
            Engine::Builtin(backend, id) => backend.page_text_lines(*id, index),
        }
    }

    /// 同一次打开的页面可同时返回原始版面和调研正文。
    pub fn read(&self, index: usize, layout: bool) -> Result<(String, Vec<RawTextLine>), PdfSysError> {
        if index >= self.count {
            return Err(PdfSysError::PageOutOfBounds { index, total: self.count });
        }
        match &self.engine {
            Engine::Worker(remote) => worker_read(remote, index, layout),
            Engine::Native(doc) => {
                let i = PdfPageIndex::try_from(index).map_err(|_| PdfSysError::PageOutOfBounds { index, total: self.count })?;
                let page = doc.pages().get(i).map_err(map_pdfium_err)?;
                read_native(&page, layout)
            }
            Engine::Builtin(backend, id) => {
                let lines = backend.page_text_lines(*id, index)?;
                Ok((research_text::research_page_text(&lines), if layout { lines } else { vec![] }))
            }
        }
    }

    /// 读取指定页面的外部超链接 URI（供 DOI / arXiv 识别复用）。
    pub fn page_link_uris(&self, index: usize) -> Vec<String> {
        if index >= self.count {
            return Vec::new();
        }
        match &self.engine {
            Engine::Worker(remote) => worker_link_uris(remote, index),
            Engine::Native(doc) => native_link_uris(doc, index, self.count),
            Engine::Builtin(_, _) => Vec::new(),
        }
    }
}

/// 通过隔离进程提取单页原始版面行，崩溃时自动降级内置解析。
fn worker_layout_only(remote: &RemoteTextDoc<'_>, index: usize) -> Result<Vec<RawTextLine>, PdfSysError> {
    let call = remote.ensure_remote().and_then(|doc_id| {
        remote.client.call("text_layout", &WorkerRequest::PageTextLines { doc_id, page: index }, &[])
    });
    match call {
        Ok((WorkerResponse::TextLines(lines), _, _)) => Ok(lines),
        Ok((WorkerResponse::Err(err), _, _)) => Err(err.into_sys()),
        Err(PdfSysError::WorkerCrashed(_)) => remote.with_fallback(|b, id| b.page_text_lines(id, index)),
        Ok(_) => Err(PdfSysError::InvalidPdf("unexpected text_layout response".into())),
        Err(err) => Err(err),
    }
}

/// 通过隔离进程读取调研正文与版面，崩溃时自动降级内置解析。
fn worker_read(remote: &RemoteTextDoc<'_>, index: usize, layout: bool) -> Result<(String, Vec<RawTextLine>), PdfSysError> {
    let call = remote.ensure_remote().and_then(|doc_id| {
        remote.client.call("text_read", &WorkerRequest::TextRead { doc_id, page: index, layout }, &[])
    });
    match call {
        Ok((WorkerResponse::TextRead { text, lines }, _, _)) => Ok((text, lines)),
        Ok((WorkerResponse::Err(err), _, _)) => Err(err.into_sys()),
        Err(PdfSysError::WorkerCrashed(_)) => remote.with_fallback(|b, id| {
            let lines = b.page_text_lines(id, index)?;
            Ok((research_text::research_page_text(&lines), if layout { lines } else { Vec::new() }))
        }),
        Ok(_) => Err(PdfSysError::InvalidPdf("unexpected text_read response".into())),
        Err(err) => Err(err),
    }
}

/// 通过隔离进程提取单页网页超链接，异常时返回空列表不中断导入。
fn worker_link_uris(remote: &RemoteTextDoc<'_>, index: usize) -> Vec<String> {
    let Ok(doc_id) = remote.ensure_remote() else { return Vec::new() };
    let Ok((WorkerResponse::LinkUris(uris), _, _)) = remote.client.call(
        "text_links",
        &WorkerRequest::TextLinkUris { doc_id, page: index },
        &[],
    ) else {
        return Vec::new();
    };
    uris
}

/// 进程内提取单页网页超链接。
fn native_link_uris(doc: &PdfDocument<'_>, index: usize, total: usize) -> Vec<String> {
    let Ok(i) = PdfPageIndex::try_from(index) else { return Vec::new() };
    let Ok(page) = doc.pages().get(i) else { return Vec::new() };
    page_links::native(&page, total).links.into_iter().filter_map(|link| match link.target {
        LinkTarget::Web(uri) => Some(uri),
        LinkTarget::Page(_, _) => None,
    }).collect()
}

/// 正文提取与元数据版面推断分开，版面异常时保留可用正文。
fn read_native(page: &PdfPage<'_>, layout: bool) -> Result<(String, Vec<RawTextLine>), PdfSysError> {
    let text = research_text::native_page(page)?;
    let lines = if layout { extract_page_text_lines(page).unwrap_or_default() } else { vec![] };
    Ok((text, lines))
}
