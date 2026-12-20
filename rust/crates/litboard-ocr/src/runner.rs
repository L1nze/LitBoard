//! OCR 批次执行、协作取消令牌、冻结附件身份与全文索引回写契约。

use crate::OcrError;
use litboard_reader_core::PageBitmap;
use litboard_types::{AttachmentId, PaperId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

/// 协作式取消令牌（线程安全、可克隆共享）。
#[derive(Debug, Clone, Default)]
pub struct OcrCancelToken {
    flag: Arc<AtomicBool>,
}

impl OcrCancelToken {
    /// 创建未取消状态的令牌。
    pub fn new() -> Self {
        Self::default()
    }

    /// 触发取消。
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// 查询是否已被取消。
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// 异步 OCR 任务启动时冻结的目标附件身份，避免切页或切文献导致错写。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrAttachmentIdentity {
    /// 文献 ID。
    pub paper_id: PaperId,
    /// 附件 ID。
    pub attachment_id: AttachmentId,
    /// 文件内容 SHA-256 指纹。
    pub fingerprint: String,
}

impl OcrAttachmentIdentity {
    /// 创建冻结的附件身份记录。
    pub fn new(
        paper_id: PaperId,
        attachment_id: AttachmentId,
        fingerprint: impl Into<String>,
    ) -> Self {
        Self {
            paper_id,
            attachment_id,
            fingerprint: fingerprint.into(),
        }
    }
}

/// OCR 进度事件（严格遵守 `page` 为 1 基页码）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrProgress {
    /// 已处理页数。
    pub done: usize,
    /// 本批待处理总页数。
    pub total: usize,
    /// 刚完成页的 1 基页码（`page_index + 1`）。
    pub page: usize,
}

/// 批次 OCR 识别结果（键严格为 0 基页索引）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrBatchResult {
    /// 启动时冻结的目标附件身份。
    pub identity: OcrAttachmentIdentity,
    /// 0 基页索引到识别文本的映射（失败页置空串）。
    pub pages: BTreeMap<usize, String>,
    /// 批次是否因取消令牌而提前中止。
    pub cancelled: bool,
}

/// OCR 回写全文索引的标准载荷（`method` 固定为 `"ocr"`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrFulltextPayload {
    /// 冻结的目标附件身份。
    pub identity: OcrAttachmentIdentity,
    /// 文本提取方式标记（固定 `"ocr"`）。
    pub method: String,
    /// 完整逐页文本数组（0 基下标对齐物理页）。
    pub pages: Vec<String>,
}

impl OcrFulltextPayload {
    /// 构造 OCR 全文索引回写载荷。
    pub fn new(identity: OcrAttachmentIdentity, pages: Vec<String>) -> Self {
        Self {
            identity,
            method: "ocr".to_owned(),
            pages,
        }
    }
}

/// 底层单页位图识别引擎 trait（供 PaddleOCR/ONNX 或测试桩实现）。
pub trait OcrEngine: Send + Sync {
    /// 识别单页位图并返回按行拼接的文本。
    fn predict_page(&self, bitmap: &PageBitmap) -> Result<String, OcrError>;
}

/// OCR 结果回写全文索引的抽象接口（由 `litboard-search` 或上层组合根实现）。
pub trait OcrIndexWriteback: Send + Sync {
    /// 将冻结附件的 OCR 全文页数组写入全文索引。
    fn write_ocr_fulltext(&self, payload: &OcrFulltextPayload) -> Result<(), OcrError>;
}

/// 后台 OCR 批次请求参数（启动时即冻结目标附件身份与页清单）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrJobRequest {
    /// 冻结的目标附件身份。
    pub identity: OcrAttachmentIdentity,
    /// 待识别的 0 基页索引列表。
    pub page_indexes: Vec<usize>,
    /// 文档总页数。
    pub total_document_pages: usize,
    /// 已有逐页文本（用于保留非本次 OCR 页文本）。
    pub existing_pages: Vec<String>,
}

/// 后台 OCR 任务句柄，支持查询冻结身份、主动取消与等待结果。
pub struct OcrJobHandle {
    identity: OcrAttachmentIdentity,
    token: OcrCancelToken,
    join: JoinHandle<Result<OcrBatchResult, OcrError>>,
}

impl OcrJobHandle {
    /// 包装后台线程句柄与取消令牌。
    pub(crate) fn new(
        identity: OcrAttachmentIdentity,
        token: OcrCancelToken,
        join: JoinHandle<Result<OcrBatchResult, OcrError>>,
    ) -> Self {
        Self {
            identity,
            token,
            join,
        }
    }

    /// 返回该后台任务冻结的目标附件身份。
    pub fn identity(&self) -> &OcrAttachmentIdentity {
        &self.identity
    }

    /// 请求取消后台 OCR 任务。
    pub fn cancel(&self) {
        self.token.cancel();
    }

    /// 阻塞等待后台 OCR 任务结束并取回结果。
    pub fn join(self) -> Result<OcrBatchResult, OcrError> {
        self.join
            .join()
            .map_err(|_| OcrError::Engine("OCR worker thread panicked".to_owned()))?
    }
}

/// 顺序识别指定 0 基页索引列表（单页失败置空串不中断整批，进度 `page` 为 1 基）。
pub fn run_ocr_batch<E, R, P>(
    identity: OcrAttachmentIdentity,
    page_indexes: &[usize],
    engine: &E,
    mut render_page: R,
    mut on_progress: P,
    token: &OcrCancelToken,
) -> OcrBatchResult
where
    E: OcrEngine + ?Sized,
    R: FnMut(usize) -> Result<PageBitmap, OcrError>,
    P: FnMut(OcrProgress),
{
    let total = page_indexes.len();
    let mut pages = BTreeMap::new();
    let mut cancelled = false;

    for (done_idx, &page_index) in page_indexes.iter().enumerate() {
        if token.is_cancelled() {
            cancelled = true;
            break;
        }
        let text = render_page(page_index)
            .and_then(|bmp| engine.predict_page(&bmp))
            .unwrap_or_default();
        pages.insert(page_index, text);
        on_progress(OcrProgress {
            done: done_idx + 1,
            total,
            page: page_index + 1,
        });
    }
    if token.is_cancelled() {
        cancelled = true;
    }
    OcrBatchResult {
        identity,
        pages,
        cancelled,
    }
}

/// 将 0 基 OCR 页结果合并回完整文档页数组（保留未被本次 OCR 覆盖的已有页文本）。
pub fn merge_ocr_into_pages(
    existing_pages: &[String],
    total_pages: usize,
    ocr_pages: &BTreeMap<usize, String>,
) -> Vec<String> {
    let max_idx = ocr_pages.keys().next_back().map_or(0, |&k| k + 1);
    let len = existing_pages.len().max(total_pages).max(max_idx);
    let mut out = vec![String::new(); len];
    for (idx, text) in existing_pages.iter().enumerate() {
        out[idx] = text.clone();
    }
    for (&page_idx, text) in ocr_pages {
        if page_idx < out.len() {
            out[page_idx] = text.clone();
        }
    }
    out
}
