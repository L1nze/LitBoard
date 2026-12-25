//! 基于隔离 PDFium 子进程的 `PdfBackend` 实现：崩溃后按原字节自动重建句柄，不中断阅读器。

use crate::annotations::write_annotations_incremental;
use crate::types::{
    BackendInfo, PdfMetadata, RawOutlineItem, RawPageInfo, RawPdfAnnotation, RawPixmap,
    RawTextLine, WriteAnnotationsOptions, WriteAnnotationsResult,
};
use crate::worker_client::PdfWorkerClient;
use crate::worker_proto::{WorkerRequest, WorkerResponse};
use crate::{PageLinks, PdfBackend, PdfSysError};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// 本地保存的文档字节与远程子进程句柄映射。
struct WorkerDocEntry {
    bytes: Arc<Vec<u8>>,
    page_count: usize,
    metadata: PdfMetadata,
    outline: Vec<RawOutlineItem>,
    remote: Mutex<Option<(u64, u64)>>,
}

#[derive(Default)]
struct WorkerDocTable {
    next_id: u64,
    items: HashMap<u64, Arc<WorkerDocEntry>>,
}

/// 通过进程外 `--pdf-worker` 执行 PDFium 渲染与解析的安全后端。
#[derive(Clone)]
pub struct WorkerPdfBackend {
    client: PdfWorkerClient,
    docs: Arc<Mutex<WorkerDocTable>>,
}

impl WorkerPdfBackend {
    /// 探活隔离进程并创建后端；缺少 `pdfium.dll` 时返回中文错误。
    pub fn try_new(client: PdfWorkerClient) -> Result<Self, String> {
        let _ = client.ping()?;
        Ok(Self { client, docs: Arc::new(Mutex::new(WorkerDocTable::default())) })
    }

    /// 查找本地注册的文档条目。
    fn entry(&self, doc_id: u64) -> Result<Arc<WorkerDocEntry>, PdfSysError> {
        let docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        docs.items.get(&doc_id).cloned().ok_or(PdfSysError::ClosedDocument(doc_id))
    }

    /// 获取文档在当前子进程代次中的有效远程句柄；若子进程已重启则透明重开。
    fn ensure_remote(&self, entry: &WorkerDocEntry) -> Result<u64, PdfSysError> {
        let current = self.client.generation();
        if let Some((epoch, id)) = *entry.remote.lock().unwrap_or_else(|e| e.into_inner())
            && epoch == current
        {
            return Ok(id);
        }
        let (resp, _, epoch) = self.client.call("reopen", &WorkerRequest::Open, &entry.bytes)?;
        match resp {
            WorkerResponse::Opened { doc_id, .. } => {
                *entry.remote.lock().unwrap_or_else(|e| e.into_inner()) = Some((epoch, doc_id));
                Ok(doc_id)
            }
            WorkerResponse::Err(err) => Err(err.into_sys()),
            _ => Err(PdfSysError::InvalidPdf("unexpected worker reopen response".into())),
        }
    }

    /// 读取指定文档原始字节（供外层在子进程崩溃时切换纯 Rust 降级）。
    pub(crate) fn doc_bytes(&self, doc_id: u64) -> Option<Arc<Vec<u8>>> {
        self.entry(doc_id).ok().map(|e| e.bytes.clone())
    }

    /// 批量读取页面尺寸。
    pub(crate) fn page_sizes(&self, doc_id: u64) -> Result<Vec<[f64; 4]>, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let remote_id = self.ensure_remote(&entry)?;
        let (resp, _, _) = self.client.call("page_sizes", &WorkerRequest::PageSizes { doc_id: remote_id }, &[])?;
        match resp {
            WorkerResponse::PageSizes(sizes) => Ok(sizes),
            WorkerResponse::Err(err) => Err(err.into_sys()),
            _ => Err(PdfSysError::InvalidPdf("unexpected page_sizes response".into())),
        }
    }
}

impl PdfBackend for WorkerPdfBackend {
    /// 返回隔离 PDFium 后端元信息。
    fn backend_info(&self) -> BackendInfo {
        BackendInfo { name: "pdfium-worker", license: "Apache-2.0", uses_ffi: true }
    }

    /// 在隔离进程打开文档并本地保留字节以便自愈恢复。
    fn open_document(&self, bytes: &[u8]) -> Result<u64, PdfSysError> {
        let (resp, _, epoch) = self.client.call("open", &WorkerRequest::Open, bytes)?;
        let (remote_id, page_count, metadata, outline) = match resp {
            WorkerResponse::Opened { doc_id, page_count, metadata, outline } => {
                (doc_id, page_count, metadata, outline)
            }
            WorkerResponse::Err(err) => return Err(err.into_sys()),
            _ => return Err(PdfSysError::InvalidPdf("unexpected worker open response".into())),
        };
        let entry = Arc::new(WorkerDocEntry {
            bytes: Arc::new(bytes.to_vec()),
            page_count,
            metadata,
            outline,
            remote: Mutex::new(Some((epoch, remote_id))),
        });
        let mut docs = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        docs.next_id += 1;
        let id = docs.next_id;
        docs.items.insert(id, entry);
        Ok(id)
    }

    /// 关闭本地记录并尽力释放子进程句柄。
    fn close_document(&self, doc_id: u64) -> Result<(), PdfSysError> {
        let entry = self.docs.lock().unwrap_or_else(|e| e.into_inner()).items.remove(&doc_id);
        if let Some(entry) = entry
            && let Some((epoch, remote_id)) = *entry.remote.lock().unwrap_or_else(|e| e.into_inner())
        {
            self.client.close_best_effort(epoch, remote_id);
        }
        Ok(())
    }

    /// 返回文档总页数。
    fn page_count(&self, doc_id: u64) -> Result<usize, PdfSysError> {
        Ok(self.entry(doc_id)?.page_count)
    }

    /// 返回文档元数据。
    fn metadata(&self, doc_id: u64) -> Result<PdfMetadata, PdfSysError> {
        Ok(self.entry(doc_id)?.metadata.clone())
    }

    /// 返回文档目录大纲。
    fn outline(&self, doc_id: u64) -> Result<Vec<RawOutlineItem>, PdfSysError> {
        Ok(self.entry(doc_id)?.outline.clone())
    }

    /// 读取单页几何边界。
    fn page_info(&self, doc_id: u64, page_index: usize) -> Result<RawPageInfo, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let remote_id = self.ensure_remote(&entry)?;
        let req = WorkerRequest::PageInfo { doc_id: remote_id, page: page_index };
        let (resp, _, _) = self.client.call("page_info", &req, &[])?;
        match resp {
            WorkerResponse::PageInfo(info) => Ok(info),
            WorkerResponse::Err(err) => Err(err.into_sys()),
            _ => Err(PdfSysError::InvalidPdf("unexpected page_info response".into())),
        }
    }

    /// 读取单页超链接。
    fn page_links(&self, doc_id: u64, index: usize) -> Result<PageLinks, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let remote_id = self.ensure_remote(&entry)?;
        let req = WorkerRequest::PageLinks { doc_id: remote_id, page: index };
        let (resp, _, _) = self.client.call("page_links", &req, &[])?;
        match resp {
            WorkerResponse::PageLinks(links) => Ok(links),
            WorkerResponse::Err(err) => Err(err.into_sys()),
            _ => Err(PdfSysError::InvalidPdf("unexpected page_links response".into())),
        }
    }

    /// 读取单页文本行与逐字四边形。
    fn page_text_lines(&self, doc_id: u64, page_index: usize) -> Result<Vec<RawTextLine>, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let remote_id = self.ensure_remote(&entry)?;
        let req = WorkerRequest::PageTextLines { doc_id: remote_id, page: page_index };
        let (resp, _, _) = self.client.call("page_text_lines", &req, &[])?;
        match resp {
            WorkerResponse::TextLines(lines) => Ok(lines),
            WorkerResponse::Err(err) => Err(err.into_sys()),
            _ => Err(PdfSysError::InvalidPdf("unexpected page_text_lines response".into())),
        }
    }

    /// 光栅化单页并接收原始 RGBA 像素块。
    fn render_page_rgba(&self, doc_id: u64, page_index: usize, scale: f64, rotation: u16) -> Result<RawPixmap, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let remote_id = self.ensure_remote(&entry)?;
        let req = WorkerRequest::RenderPage { doc_id: remote_id, page: page_index, scale, rotation };
        let (resp, rgba, _) = self.client.call("render_page", &req, &[])?;
        match resp {
            WorkerResponse::Pixmap { width, height } => Ok(RawPixmap { width, height, rgba }),
            WorkerResponse::Err(err) => Err(err.into_sys()),
            _ => Err(PdfSysError::InvalidPdf("unexpected render_page response".into())),
        }
    }

    /// 读取文档全部内嵌批注。
    fn read_annotations(&self, doc_id: u64) -> Result<Vec<RawPdfAnnotation>, PdfSysError> {
        let entry = self.entry(doc_id)?;
        let remote_id = self.ensure_remote(&entry)?;
        let req = WorkerRequest::ReadAnnotations { doc_id: remote_id };
        let (resp, _, _) = self.client.call("read_annotations", &req, &[])?;
        match resp {
            WorkerResponse::Annotations(anns) => Ok(anns),
            WorkerResponse::Err(err) => Err(err.into_sys()),
            _ => Err(PdfSysError::InvalidPdf("unexpected read_annotations response".into())),
        }
    }

    /// 批注写回由纯 Rust 增量写入模块完成，无需经过 FFI。
    fn write_annotations(
        &self,
        bytes: &[u8],
        annotations: &[RawPdfAnnotation],
        options: WriteAnnotationsOptions,
    ) -> Result<WriteAnnotationsResult, PdfSysError> {
        write_annotations_incremental(bytes, annotations, options)
    }
}
