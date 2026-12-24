//! 阅读器后台识别，渲染、推理和索引均使用启动时的附件。

use super::{SharedWaker, wake_ui};
use crate::actions_library::now_millis;
use crate::reader_services::{primary_attachment, render_doc_raw_bitmap_dpr};
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_ocr::{OcrAttachmentIdentity, OcrCancelToken, OcrEngine, run_ocr_batch};
use litboard_reader_pdf::PdfDocument;
use litboard_search::SharedFulltextStore;
use litboard_types::AttachmentId;
use litboard_ui::reader_types::{ReaderOcrMailbox, ReaderOcrUpdate as Update};
use std::path::PathBuf;
use std::sync::{Arc, Weak, mpsc::Sender};

struct ReaderOcrJob {
    id: OcrAttachmentIdentity,
    primary: bool,
    source: Arc<[u8]>,
    path: Option<PathBuf>,
    pages: Vec<usize>,
    engine: Arc<dyn OcrEngine>,
    token: OcrCancelToken,
    store: Weak<SharedFulltextStore>,
    tx: Sender<Update>,
    waker: Option<SharedWaker>,
}

impl ReaderOcrJob {
    /// 通知界面刷新，标签关闭后取消任务。
    fn notify(&self, update: Update) {
        if self.tx.send(update).is_err() { self.token.cancel(); }
        if let Some(waker) = &self.waker { wake_ui(waker); }
    }

    /// 在后台独立打开冻结的 PDF 快照。
    fn execute(&self) -> Result<Update, String> {
        let pdf = PdfDocument::open(&self.source).map_err(|e| e.to_string())?;
        let doc = LoadedReaderDoc::Pdf(pdf, None);
        let mut batch = run_ocr_batch(self.id.clone(), &self.pages, self.engine.as_ref(),
            |i| render_doc_raw_bitmap_dpr(&doc, i, 150, 100),
            |p| self.notify(Update::Progress(((p.done * 100 / p.total.max(1)).min(99)) as u8)),
            &self.token);
        if batch.cancelled { return Err("OCR 已取消".into()); }
        if let Some(path) = &self.path && std::fs::read(path).map_err(|e| e.to_string())? != self.source.as_ref() {
            return Err("附件已改变，未写入识别结果".into());
        }
        let store = self.store.upgrade().ok_or("原文献库已关闭")?;
        let count = store.with_store(|store| store.merge_ocr_batch(&batch, doc.page_count(), self.primary, &self.token, now_millis()))
            .map_err(|e| format!("OCR 回写失败：{e}"))?;
        if count == 0 { return Err("未识别到正文，已保留原索引".into()); }
        batch.pages.retain(|_, text| !text.trim().is_empty());
        Ok(Update::Finished(batch.pages))
    }

    /// 将后台完成消息发回原标签。
    fn run(self) { self.notify(self.execute().unwrap_or_else(Update::Failed)); }
}

impl AppState {
    /// 冻结当前附件、页码和已打开文档指纹。
    fn prepare_reader_ocr(&mut self, tab_id: &str, full: bool) -> Result<ReaderOcrJob, String> {
        self.ensure_fulltext_loaded();
        let store = Arc::downgrade(self.fulltext.as_ref().ok_or("无法打开全文索引")?);
        let Some(LoadedReaderDoc::Pdf(pdf, path)) = self.open_docs.get(tab_id) else { return Err("仅支持 PDF 识别".into()) };
        let tab = self.view.reader_tabs.iter().find(|t| t.id == tab_id).ok_or("未找到标签")?;
        let paper = self.workspace_ref().papers.iter().find(|p| p.id == tab.paper_id).ok_or("未找到文献")?;
        let primary = primary_attachment(paper) == tab.attachment_id;
        let att = AttachmentId::new(tab.attachment_id.clone()).map_err(|_| "附件标识无效")?;
        let id = OcrAttachmentIdentity::new(tab.paper_id.clone(), att, pdf.fingerprint());
        let pages = if full { (0..tab.page_count).collect() } else { vec![tab.page_index] };
        let (tx, mailbox) = ReaderOcrMailbox::channel();
        let job = ReaderOcrJob {
            id, primary, source: pdf.source_bytes(), path: path.clone(), pages,
            engine: self.ocr_engine.clone(), token: OcrCancelToken::new(), store, tx, waker: self.settings_rt.bg.waker.clone(),
        };
        if let Some(old) = self.ocr_cancel_token.replace(job.token.clone()) { old.cancel(); }
        for t in &mut self.view.reader_tabs {
            if t.ocr_running { (t.ocr_running, t.ocr_mailbox, t.ocr_status) = (false, None, "已取消 OCR 任务".into()); }
            if t.id == tab_id {
                (t.ocr_running, t.ocr_progress_pct, t.ocr_status) = (true, 0, "正在识别…".into());
                t.ocr_mailbox = Some(mailbox.clone());
            }
        }
        Ok(job)
    }

    /// 恢复或迁移库前释放阅读器数据库连接。
    pub fn release_reader_storage(&mut self) {
        if let Some(token) = self.ocr_cancel_token.take() { token.cancel(); }
        self.fulltext = None;
        self.memory_readpos.clear();
    }

    /// 启动后台任务，可无窗口运行。
    pub fn start_reader_ocr(&mut self, tab_id: &str, full: bool) -> Result<(), String> {
        let job = self.prepare_reader_ocr(tab_id, full)?;
        if let Err(e) = std::thread::Builder::new().name("reader-ocr".into()).spawn(move || job.run()) {
            self.poll_reader_ocr();
            return Err(e.to_string());
        }
        Ok(())
    }

    /// 桌面异步执行，无事件循环时同步返回。
    pub(crate) fn reader_run_ocr(&mut self, tab_id: &str, full: bool, fx: &mut DispatchEffects) {
        let live = self.settings_rt.bg.waker.as_ref().is_some_and(|s| s.lock().is_ok_and(|w| w.is_some()));
        if live {
            if let Err(err) = self.start_reader_ocr(tab_id, full) { fx.toast = Some(err); }
        } else {
            match self.prepare_reader_ocr(tab_id, full) {
                Ok(job) => { job.run(); fx.toast = self.poll_reader_ocr(); }
                Err(err) => fx.toast = Some(err),
            }
        }
    }

    /// 非阻塞同步任务结果至启动标签。
    pub(crate) fn poll_reader_ocr(&mut self) -> Option<String> {
        let t = self.view.reader_tabs.iter_mut().find(|t| t.ocr_running)?;
        match t.ocr_mailbox.as_ref()?.poll()? {
            Update::Progress(pct) => { t.ocr_progress_pct = pct; return None; }
            Update::Failed(msg) => t.ocr_status = msg,
            Update::Finished(pages) => {
                t.ocr_progress_pct = 100;
                t.is_scanned_no_text = false;
                if let Some(text) = pages.get(&t.page_index) { t.page_text = text.clone(); }
                t.ocr_status = format!("OCR 已识别 {} 页并写入全文检索", pages.len());
            }
        }
        (t.ocr_running, t.ocr_mailbox, self.ocr_cancel_token) = (false, None, None);
        let completed = t.ocr_progress_pct == 100;
        let status = t.ocr_status.clone();
        if completed { self.rebuild_projection(); }
        Some(status)
    }

    /// 已有同附件 OCR 索引时不再提示重复识别。
    pub(crate) fn suppress_indexed_ocr_banner(&mut self, tab_id: &str) {
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == tab_id && t.is_scanned_no_text) else { return };
        let Some(LoadedReaderDoc::Pdf(pdf, _)) = self.open_docs.get(tab_id) else { return };
        let (pid, att, fp) = (tab.paper_id.clone(), tab.attachment_id.clone(), pdf.fingerprint().to_owned());
        let primary = self.workspace_ref().papers.iter().find(|p| p.id == pid).is_some_and(|p| primary_attachment(p) == att);
        self.ensure_fulltext_loaded();
        let indexed = self.fulltext.as_ref().is_some_and(|store| store.with_store(|s| {
            let meta = s.entry_meta(pid.as_str(), &att).ok().flatten()
                .or_else(|| primary.then(|| s.entry_meta(pid.as_str(), "").ok().flatten()).flatten());
            meta.is_some_and(|m| m.method == "ocr" && m.has_pages && (m.fingerprint == fp || m.fingerprint.is_empty()))
        }));
        if indexed && let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.is_scanned_no_text = false;
        }
    }

    /// 取消本标签识别并丢弃迟到的消息。
    pub(crate) fn reader_cancel_ocr(&mut self, tab_id: &str, fx: &mut DispatchEffects) {
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id && t.ocr_running) else { return };
        if let Some(token) = self.ocr_cancel_token.take() { token.cancel(); }
        (tab.ocr_running, tab.ocr_mailbox, tab.ocr_status) = (false, None, "已取消 OCR 任务".into());
        fx.toast = Some(tab.ocr_status.clone());
    }
}
