//! `litboard-app` 与 `litboard-ocr`（ORT + PaddleOCR PP-OCRv5）的独立桥接模块。
//! 提供默认 ONNX 识别引擎工厂、后台模型下载状态追踪与异步批量 OCR + FulltextStore 回写执行器。

use crate::actions_library::now_millis;
use crate::runner::SharedWaker;
use litboard_ocr::{
    HttpModelDownloader, ModelDownloader, OcrDataStatus, OcrEngine, OcrError, OcrFulltextPayload,
    OcrIndexWriteback, OcrJobHandle, OcrJobRequest, OcrProgress, OcrService, PaddleOrtOcrEngine,
};
use litboard_reader_core::PageBitmap;
use litboard_search::{FulltextEntry, FulltextStore};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

/// 创建基于 `<config_dir>/ocr/paddle` 的默认真实 PaddleOCR ONNX Runtime 识别引擎（首次调用自动补齐模型）。
pub fn create_default_ocr_engine(config_dir: &Path) -> Arc<dyn OcrEngine> {
    Arc::new(AutoDownloadOrtEngine {
        config_dir: config_dir.to_path_buf(),
        inner: PaddleOrtOcrEngine::new(config_dir.join("ocr").join("paddle")),
    })
}

/// 真实运行态 ORT 引擎包装：若 `<config_dir>/ocr/paddle` 缺失模型则自动通过 `HttpModelDownloader` 补齐。
struct AutoDownloadOrtEngine {
    config_dir: PathBuf,
    inner: PaddleOrtOcrEngine,
}

impl OcrEngine for AutoDownloadOrtEngine {
    fn predict_page(&self, bitmap: &PageBitmap) -> Result<String, OcrError> {
        let svc = OcrService::new(&self.config_dir);
        if !svc.data_status().ready {
            svc.ensure_data(&HttpModelDownloader::new(), |_| {})?;
        }
        self.inner.predict_page(bitmap)
    }
}

/// 后台 OCR 模型下载状态快照（供主界面渲染下载进度与就绪态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrModelDownloadState {
    /// 空闲或已检查。
    Idle(OcrDataStatus),
    /// 正在下载指定模型文件。
    Downloading {
        /// 当前下载文件名（`det.tar` / `rec.tar`）。
        file_name: String,
        /// 已接收字节数。
        received_bytes: usize,
        /// 响应总字节数（若服务端提供）。
        total_bytes: Option<usize>,
    },
    /// 所有模型均已就绪。
    Ready(OcrDataStatus),
    /// 下载失败及错误说明。
    Failed(String),
}

/// 将 `OcrFulltextPayload` 写入 `FulltextStore` FTS5 索引的线程安全桥接写回器。
pub struct FulltextStoreWriteback {
    store: Arc<Mutex<FulltextStore>>,
}

impl FulltextStoreWriteback {
    /// 包装线程安全共享 `FulltextStore` 实例。
    pub fn new(store: Arc<Mutex<FulltextStore>>) -> Self {
        Self { store }
    }
}

impl OcrIndexWriteback for FulltextStoreWriteback {
    fn write_ocr_fulltext(&self, payload: &OcrFulltextPayload) -> Result<(), OcrError> {
        let entry = FulltextEntry {
            paper_id: payload.identity.paper_id.as_str().to_owned(),
            attachment_id: payload.identity.attachment_id.as_str().to_owned(),
            fingerprint: payload.identity.fingerprint.clone(),
            method: payload.method.clone(),
            pages: payload.pages.clone(),
            updated_at: now_millis(),
        };
        let guard = self.store.lock().unwrap_or_else(|e| e.into_inner());
        guard.put(&entry).map(|_| ()).map_err(|e| OcrError::Writeback(e.to_string()))
    }
}

/// 独立 OCR ORT 桥接控制器：管理模型下载状态、懒加载引擎与异步批量 OCR 任务。
pub struct OcrOrtBridge {
    service: OcrService,
    engine: Arc<PaddleOrtOcrEngine>,
    download_state: Arc<Mutex<OcrModelDownloadState>>,
    waker: SharedWaker,
}

impl OcrOrtBridge {
    /// 基于应用配置目录与共享 `SharedWaker` 创建桥接控制器。
    pub fn new(config_dir: impl Into<PathBuf>, waker: SharedWaker) -> Self {
        let dir = config_dir.into();
        let service = OcrService::new(&dir);
        let initial = service.data_status();
        let state = if initial.ready {
            OcrModelDownloadState::Ready(initial)
        } else {
            OcrModelDownloadState::Idle(initial)
        };
        let engine = Arc::new(service.create_ort_engine());
        Self {
            service,
            engine,
            download_state: Arc::new(Mutex::new(state)),
            waker,
        }
    }

    /// 返回当前模型目录就绪状态。
    pub fn data_status(&self) -> OcrDataStatus {
        self.service.data_status()
    }

    /// 读取当前后台模型下载状态快照。
    pub fn download_state(&self) -> OcrModelDownloadState {
        self.download_state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// 返回底层 `OcrEngine` trait 对象句柄。
    pub fn engine(&self) -> Arc<dyn OcrEngine> {
        Arc::clone(&self.engine) as Arc<dyn OcrEngine>
    }

    /// 主动释放空闲中的 ONNX 会话以回收内存。
    pub fn release_idle_sessions(&self) {
        self.engine.release_sessions();
    }

    /// 取消当前正在运行的后台 OCR 批次。
    pub fn cancel_ocr(&self) {
        self.service.cancel();
    }

    /// 启动后台线程使用 `HttpModelDownloader` 自动补齐 `det.tar` / `rec.tar`。
    pub fn start_model_download(&self) -> thread::JoinHandle<()> {
        let state_ref = Arc::clone(&self.download_state);
        let waker_ref = Arc::clone(&self.waker);
        let cb_state = Arc::clone(&state_ref);
        let cb_waker = Arc::clone(&waker_ref);
        let downloader = HttpModelDownloader::new().with_progress_callback(Arc::new(move |name, got, total| {
            let mut g = cb_state.lock().unwrap_or_else(|e| e.into_inner());
            *g = OcrModelDownloadState::Downloading {
                file_name: name.to_owned(),
                received_bytes: got,
                total_bytes: total,
            };
            wake_ui(&cb_waker);
        }));
        self.start_model_download_with(Arc::new(downloader))
    }

    /// 使用自定义 `ModelDownloader` 异步补齐模型文件（供离线测试注入）。
    pub fn start_model_download_with<D>(&self, downloader: Arc<D>) -> thread::JoinHandle<()>
    where
        D: ModelDownloader + Send + Sync + 'static,
    {
        let config_dir = self.service.config_dir().to_path_buf();
        let state_ref = Arc::clone(&self.download_state);
        let waker_ref = Arc::clone(&self.waker);
        thread::spawn(move || {
            let svc = OcrService::new(config_dir);
            let res = svc.ensure_data(downloader.as_ref(), |_| {});
            let mut g = state_ref.lock().unwrap_or_else(|e| e.into_inner());
            *g = match res {
                Ok(st) => OcrModelDownloadState::Ready(st),
                Err(err) => OcrModelDownloadState::Failed(err.to_string()),
            };
            drop(g);
            wake_ui(&waker_ref);
        })
    }

    /// 异步启动扫描件多页 OCR 并可选自动回写 `FulltextStore` FTS5 索引。
    pub fn spawn_ocr_pages<R, P>(
        &self,
        request: OcrJobRequest,
        render_page: R,
        on_progress: P,
        fulltext_store: Option<Arc<Mutex<FulltextStore>>>,
    ) -> Result<OcrJobHandle, OcrError>
    where
        R: FnMut(usize) -> Result<PageBitmap, OcrError> + Send + 'static,
        P: FnMut(OcrProgress) + Send + 'static,
    {
        let wb: Option<Arc<dyn OcrIndexWriteback>> =
            fulltext_store.map(|s| Arc::new(FulltextStoreWriteback::new(s)) as Arc<dyn OcrIndexWriteback>);
        self.service
            .spawn_ocr_pages(request, self.engine(), render_page, on_progress, wb)
    }
}

/// 唤醒空闲主窗口立即刷新下载/识别状态。
fn wake_ui(waker: &SharedWaker) {
    if let Ok(guard) = waker.lock()
        && let Some(w) = guard.as_ref()
    {
        w.wake();
    }
}
