//! 目录导入任务：扫描线程只读，主循环逐文件提交。

#[path = "folder_import_path.rs"]
mod import_path;

use crate::pdf_direct_import::DocumentImportResult;
use crate::state::{AppState, DispatchEffects};
use litboard_import::folder::{FolderDocument, FolderDocumentScan, scan_document_paths};
use litboard_ui::UiLanguage;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

pub(crate) struct FolderImportJob {
    target: Option<String>,
    window: u64,
    cancel: Arc<AtomicBool>,
    phase: ImportPhase,
    done: usize,
    total: usize,
    stats: DocumentImportResult,
    failed: usize,
    last_error: Option<String>,
    scan_notices: String,
}

enum ImportPhase {
    Scanning(mpsc::Receiver<Result<FolderDocumentScan, String>>),
    Importing(VecDeque<FolderDocument>),
}

enum ImportError {
    File(String),
    Fatal(String),
}

enum ImportStep {
    Continue(Option<String>),
    Finish(String),
}

impl Drop for FolderImportJob {
    /// 释放目录导入任务时发送扫描取消信号。
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl FolderImportJob {
    /// 启动后台目录扫描并初始化导入进度。
    fn start(roots: Vec<PathBuf>, target: Option<String>, window: u64) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("scan-import-folders".into())
            .spawn(move || {
                let _ = tx.send(scan_document_paths(&roots, &worker_cancel));
            })
            .map_err(|e| format!("无法启动目录扫描：{e}"))?;
        Ok(Self {
            target,
            window,
            cancel,
            phase: ImportPhase::Scanning(rx),
            done: 0,
            total: 0,
            stats: DocumentImportResult::default(),
            failed: 0,
            last_error: None,
            scan_notices: String::new(),
        })
    }

    /// 汇总目录导入进度、各项计数及最近错误。
    fn summary(&self, status: &str) -> String {
        let s = &self.stats;
        let mut summary = format!(
            "文件夹导入{status}（{}/{}）：新增 {} 篇、匹配 {} 篇、追加附件 {} 个、追加归属 {} 项、索引 {} 个、索引失败 {} 个、读取或导入失败 {} 个",
            self.done, self.total, s.added, s.matched, s.attached, s.filed,
            s.indexed, s.index_failed, self.failed,
        );
        summary.push_str(&self.scan_notices);
        if self.done < self.total {
            summary.push_str(&format!("；未处理 {} 个", self.total - self.done));
        }
        if let Some(error) = &self.last_error {
            summary.push_str(&format!("；最后失败：{error}"));
        }
        summary
    }

    /// 按失败数量确定导入完成状态并生成摘要。
    fn completion_summary(&self) -> String {
        let status = if self.failed == 0 {
            "完成"
        } else if self.failed == self.total {
            "失败"
        } else {
            "完成（部分失败）"
        };
        self.summary(status)
    }

    /// 累计导入失败及处理数量，保存最近错误。
    fn record_error(&mut self, error: String) {
        self.done += 1;
        self.failed += 1;
        self.last_error = Some(error);
    }

    /// 累计成功处理文档的导入及索引统计。
    fn record(&mut self, result: DocumentImportResult) {
        self.done += 1;
        self.stats.added += result.added;
        self.stats.matched += result.matched;
        self.stats.attached += result.attached;
        self.stats.filed += result.filed;
        self.stats.indexed += result.indexed;
        self.stats.index_failed += result.index_failed;
    }

    /// 生成当前待导入文件及处理进度提示。
    fn progress(&self) -> Option<String> {
        let ImportPhase::Importing(files) = &self.phase else { return None };
        let file = files.front()?;
        Some(format!(
            "正在导入文件夹（{}/{}，失败 {} 个）：{}",
            self.done, self.total, self.failed, file.path.display(),
        ))
    }

    /// 接收后台扫描结果，处理等待、完成及异常退出。
    fn handle_scan_result(
        &mut self, result: Result<Result<FolderDocumentScan, String>, mpsc::TryRecvError>,
    ) -> ImportStep {
        match result {
            Ok(Ok(scan)) => self.accept_scan(scan),
            Ok(Err(err)) => ImportStep::Finish(format!("文件夹扫描失败：{err}")),
            Err(mpsc::TryRecvError::Disconnected) => {
                ImportStep::Finish("文件夹扫描线程异常退出".into())
            }
            Err(mpsc::TryRecvError::Empty) => ImportStep::Continue(None),
        }
    }

    /// 统计扫描结果及错误，建立待导入文档队列。
    fn accept_scan(&mut self, scan: FolderDocumentScan) -> ImportStep {
        self.total = scan.documents.len() + scan.errors.len();
        for (label, count) in [("跳过隐藏项", scan.skipped_hidden),
            ("跳过不支持的文件", scan.skipped_unsupported), ("跳过链接", scan.skipped_links)] {
            if count > 0 { self.scan_notices.push_str(&format!("；{label} {count} 个")); }
        }
        if self.total == 0 {
            return ImportStep::Finish(format!("文件夹内没有可导入的文档{}", self.scan_notices));
        }
        for error in scan.errors {
            self.record_error(error);
        }
        if scan.documents.is_empty() {
            return ImportStep::Finish(self.completion_summary());
        }
        let notice = self.last_error.as_ref().map(|error| {
            format!("扫描时有 {} 项读取失败：{error}", self.failed)
        });
        self.phase = ImportPhase::Importing(scan.documents.into());
        ImportStep::Continue(notice)
    }
}

impl AppState {
    /// 目录选择和系统拖放入口，扫描开始时固定目标。
    pub fn start_folder_import(
        &mut self, roots: Vec<PathBuf>, target: Option<String>,
    ) -> Result<(), String> {
        if roots.is_empty() {
            return Ok(());
        }
        if self.integrations.folder_import.is_some() {
            return Err("已有目录导入任务，请先完成或取消".into());
        }
        self.check_import_target(target.as_deref())?;
        let job = FolderImportJob::start(roots, target, self.view.workspace_window_id)?;
        self.reveal_library_for_import();
        self.integrations.folder_import = Some(job);
        self.view.integrations.folder_import_running = true;
        self.view.status_banner = Some("正在扫描导入文件夹…".into());
        Ok(())
    }

    /// 每帧最多提交一个文档。
    pub fn poll_folder_import(&mut self) -> Option<String> {
        let mut job = self.integrations.folder_import.take()?;
        let step = match &mut job.phase {
            ImportPhase::Scanning(rx) => {
                let result = rx.try_recv();
                job.handle_scan_result(result)
            }
            ImportPhase::Importing(files) => match files.pop_front() {
                Some(file) => self.poll_folder_document(&mut job, &file),
                None => ImportStep::Finish(job.completion_summary()),
            },
        };
        let notice = match step {
            ImportStep::Continue(notice) => notice,
            ImportStep::Finish(message) => return self.finish_folder_import(message),
        };
        if let Some(progress) = job.progress() {
            self.view.status_banner = Some(progress);
        } else if matches!(job.phase, ImportPhase::Importing(_)) {
            return self.finish_folder_import(job.completion_summary());
        }
        self.integrations.folder_import = Some(job);
        notice
    }

    /// 导入单个文档并刷新列表，按错误类型跳过或中止。
    fn poll_folder_document(&mut self, job: &mut FolderImportJob, file: &FolderDocument) -> ImportStep {
        let reveal = job.window == self.view.workspace_window_id;
        let result = self.import_folder_document(file, job.target.as_deref(), reveal);
        self.rebuild_projection();
        self.refresh_attachment_local_flags();
        match result {
            Ok(result) => {
                job.record(result);
                ImportStep::Continue(None)
            }
            Err(ImportError::File(err)) => {
                let msg = format!("{}：{err}", file.path.display());
                job.record_error(msg.clone());
                ImportStep::Continue(Some(format!("跳过文档：{msg}")))
            }
            Err(ImportError::Fatal(err)) => {
                job.record_error(format!("{}：{err}", file.path.display()));
                ImportStep::Finish(job.summary("已中止"))
            }
        }
    }

    /// 取消扫描或下一文件的处理。
    pub(crate) fn cancel_folder_import(&mut self, fx: &mut DispatchEffects) {
        let Some(job) = self.integrations.folder_import.take() else { return };
        let status = if matches!(job.phase, ImportPhase::Scanning(_)) {
            "文件夹扫描已取消，未导入文档".into()
        } else {
            job.summary("已取消")
        };
        fx.toast = self.finish_folder_import(status);
    }

    /// 结束目录导入运行状态并展示最终消息。
    fn finish_folder_import(&mut self, mut message: String) -> Option<String> {
        if self.library.is_none() {
            message.push_str(match self.view.language {
                UiLanguage::ZhCn => "。导入结果仅在本次演示会话有效。",
                UiLanguage::EnUs => " Demo imports are available for this session only.",
            });
        } else {
            self.maybe_auto_refresh_visible_ranks();
        }
        self.view.integrations.folder_import_running = false;
        self.view.status_banner = Some(message.clone());
        Some(message)
    }
}
