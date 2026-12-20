//! OCR 识别门面：管理 PaddleOCR 模型、后台任务冻结附件身份、取消令牌与全文索引回写契约。

#![forbid(unsafe_code)]

mod models;
mod runner;

pub use models::{
    ModelDownloadProgress, ModelDownloader, OCR_MODEL_SPECS, OcrDataStatus, OcrModelSpec,
    check_model_status, ensure_model_files,
};
pub use runner::{
    OcrAttachmentIdentity, OcrBatchResult, OcrCancelToken, OcrEngine, OcrFulltextPayload,
    OcrIndexWriteback, OcrJobHandle, OcrJobRequest, OcrProgress, merge_ocr_into_pages,
    run_ocr_batch,
};

use litboard_reader_core::PageBitmap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use thiserror::Error;

/// OCR 服务与模型管理错误。
#[derive(Debug, Error)]
pub enum OcrError {
    /// 模型文件缺失或尚未就绪。
    #[error("OCR models not ready, missing: {0:?}")]
    ModelsNotReady(Vec<String>),
    /// 模型下载失败。
    #[error("model download failed for {name}: {reason}")]
    DownloadFailed {
        /// 模型文件名。
        name: String,
        /// 失败原因。
        reason: String,
    },
    /// OCR 任务被取消。
    #[error("OCR task cancelled")]
    Cancelled,
    /// 渲染或识别引擎执行错误。
    #[error("OCR engine error: {0}")]
    Engine(String),
    /// 索引回写失败。
    #[error("OCR index writeback error: {0}")]
    Writeback(String),
    /// 文件系统 IO 错误。
    #[error("OCR io error: {0}")]
    Io(String),
}

/// OCR 对外统一门面，保持 `data_status` / `ensure_data` / `ocr_pages` / `cancel` 契约。
pub struct OcrService {
    config_dir: PathBuf,
    active_token: Mutex<Option<OcrCancelToken>>,
}

impl OcrService {
    /// 基于应用配置目录创建 OCR 门面（模型存放在 `<config_dir>/ocr/paddle`）。
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
            active_token: Mutex::new(None),
        }
    }

    /// 返回 PaddleOCR 模型目录路径。
    pub fn model_dir(&self) -> PathBuf {
        self.config_dir.join("ocr").join("paddle")
    }

    /// 查询模型就绪状态（对齐 `LitOcr.dataStatus`）。
    pub fn data_status(&self) -> OcrDataStatus {
        check_model_status(&self.model_dir())
    }

    /// 幂等补齐缺失模型文件（对齐 `LitOcr.ensureData`）。
    pub fn ensure_data<D, F>(
        &self,
        downloader: &D,
        on_progress: F,
    ) -> Result<OcrDataStatus, OcrError>
    where
        D: ModelDownloader,
        F: FnMut(ModelDownloadProgress),
    {
        ensure_model_files(&self.model_dir(), downloader, on_progress)
    }

    /// 同步执行批次 OCR（输入与结果页索引 0 基，进度 `page` 为 1 基）。
    pub fn ocr_pages<E, R, P>(
        &self,
        identity: OcrAttachmentIdentity,
        page_indexes: &[usize],
        engine: &E,
        render_page: R,
        on_progress: P,
    ) -> Result<OcrBatchResult, OcrError>
    where
        E: OcrEngine,
        R: FnMut(usize) -> Result<PageBitmap, OcrError>,
        P: FnMut(OcrProgress),
    {
        self.ensure_ready()?;
        let token = self.reset_active_token();
        Ok(run_ocr_batch(
            identity,
            page_indexes,
            engine,
            render_page,
            on_progress,
            &token,
        ))
    }

    /// 在后台线程执行 OCR 并可选回写全文索引（启动时即冻结目标附件身份）。
    pub fn spawn_ocr_pages<E, R, P, W>(
        &self,
        request: OcrJobRequest,
        engine: Arc<E>,
        render_page: R,
        on_progress: P,
        writeback: Option<Arc<W>>,
    ) -> Result<OcrJobHandle, OcrError>
    where
        E: OcrEngine + 'static,
        R: FnMut(usize) -> Result<PageBitmap, OcrError> + Send + 'static,
        P: FnMut(OcrProgress) + Send + 'static,
        W: OcrIndexWriteback + 'static,
    {
        self.ensure_ready()?;
        let token = self.reset_active_token();
        let worker_token = token.clone();
        let identity = request.identity.clone();
        let handle = std::thread::spawn(move || {
            let batch = run_ocr_batch(
                request.identity,
                &request.page_indexes,
                engine.as_ref(),
                render_page,
                on_progress,
                &worker_token,
            );
            if !batch.cancelled
                && let Some(store) = writeback
            {
                let merged = merge_ocr_into_pages(
                    &request.existing_pages,
                    request.total_document_pages,
                    &batch.pages,
                );
                let payload = OcrFulltextPayload::new(batch.identity.clone(), merged);
                store.write_ocr_fulltext(&payload)?;
            }
            Ok(batch)
        });
        Ok(OcrJobHandle::new(identity, token, handle))
    }

    /// 取消当前正在运行的 OCR 任务（对齐 `LitOcr.cancel`）。
    pub fn cancel(&self) {
        if let Some(token) = self
            .active_token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            token.cancel();
        }
    }

    /// 确认模型已就绪。
    fn ensure_ready(&self) -> Result<(), OcrError> {
        let status = check_model_status(&self.model_dir());
        if status.ready {
            Ok(())
        } else {
            Err(OcrError::ModelsNotReady(status.missing))
        }
    }

    /// 签发新的活跃取消令牌并取消旧任务。
    fn reset_active_token(&self) -> OcrCancelToken {
        let mut guard = self.active_token.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = guard.as_ref() {
            prev.cancel();
        }
        let next = OcrCancelToken::new();
        *guard = Some(next.clone());
        next
    }

    /// 返回底层配置根目录路径。
    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }
}
