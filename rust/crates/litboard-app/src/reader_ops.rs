//! 交互式阅读器动作分发：位图缩放、页码跳转、新建批注落盘/写回 PDF、摘录进笔记、翻译与 OCR。

use crate::actions_library::now_millis;
use crate::reader_services::{
    TranslateClient, TranslateRequest, build_annotation_snapshot, project_annotations_for_paper,
    render_doc_cpui_bitmap, render_doc_raw_bitmap, to_reader_annotation, write_ocr_payload_to_store,
};
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_model::{NoteSnapshot, PaperSnapshot, normalize_paper};
use litboard_ocr::{
    OcrAttachmentIdentity, OcrCancelToken, OcrEngine, OcrFulltextPayload, merge_ocr_into_pages,
    run_ocr_batch,
};
use litboard_reader_core::ReaderAnnotation;
use litboard_search::{FulltextStore, SharedFulltextStore};
use litboard_types::{AttachmentId, PaperId};
use litboard_ui::ReaderAction;
use std::sync::Arc;

impl AppState {
    /// 注入自定义翻译客户端（用于离线测试 Mock 或自定义翻译实现）。
    pub fn set_translate_client(&mut self, client: Arc<dyn TranslateClient>) {
        self.translate_client = client;
    }

    /// 注入自定义 OCR 引擎（用于真实 PaddleOCR 绑定或确定性测试桩）。
    pub fn set_ocr_engine(&mut self, engine: Arc<dyn OcrEngine>) {
        self.ocr_engine = engine;
    }

    /// 分发交互式阅读器全部动作。
    pub(crate) fn dispatch_reader(&mut self, action: ReaderAction, fx: &mut DispatchEffects) {
        match action {
            ReaderAction::JumpToPage { tab_id, page_1based } => self.reader_jump_page(&tab_id, page_1based),
            ReaderAction::SetZoom { tab_id, zoom_pct } => self.reader_set_zoom(&tab_id, zoom_pct),
            ReaderAction::ToggleViewMode { tab_id, bitmap_mode } => {
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.bitmap_mode = bitmap_mode;
                }
            }
            ReaderAction::CreateAnnotation { tab_id, kind, color_hex, text, comment, write_back_pdf } => {
                self.reader_create_annotation(&tab_id, &kind, color_hex, &text, &comment, write_back_pdf, fx);
            }
            ReaderAction::ExcerptToNote { paper_id, text, comment, create_new_note } => {
                self.reader_excerpt_to_note(&paper_id, &text, &comment, create_new_note, fx);
            }
            ReaderAction::TranslateSelection { tab_id, text, target_lang, api_key } => {
                self.reader_translate_selection(&tab_id, &text, &target_lang, &api_key, fx);
            }
            ReaderAction::CopyText(text) => self.copy_text_effect("reader:copy", text, fx),
            ReaderAction::RunOcr { tab_id, full_document } => self.reader_run_ocr(&tab_id, full_document, fx),
            ReaderAction::CancelOcr { tab_id } => self.reader_cancel_ocr(&tab_id, fx),
        }
    }

    /// 跳转到指定 1 基页码并重新光栅化位图。
    fn reader_jump_page(&mut self, tab_id: &str, page_1based: usize) {
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        let max_idx = doc.page_count().saturating_sub(1);
        let idx = page_1based.saturating_sub(1).min(max_idx);
        tab.page_index = idx;
        tab.page_jump_input = (idx + 1).to_string();
        tab.page_text = doc.page_text(idx);
        tab.page_bitmap = render_doc_cpui_bitmap(doc, idx, tab.zoom_pct);
    }

    /// 调整阅读器缩放比例（50–250%）并按新比例重绘当前页位图。
    fn reader_set_zoom(&mut self, tab_id: &str, zoom_pct: u16) {
        let clamped = zoom_pct.clamp(50, 250);
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        tab.zoom_pct = clamped;
        tab.page_bitmap = render_doc_cpui_bitmap(doc, tab.page_index, clamped);
    }

    /// 在当前页创建高亮/下划线/笔记批注并持久化到 SQLite（可选写回本地 PDF）。
    #[allow(clippy::too_many_arguments)]
    fn reader_create_annotation(
        &mut self,
        tab_id: &str,
        kind: &str,
        color_hex: u32,
        text: &str,
        comment: &str,
        write_back_pdf: bool,
        fx: &mut DispatchEffects,
    ) {
        let clean = text.trim();
        if clean.is_empty() {
            return;
        }
        let Some((paper_id, page_index)) = self
            .view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| (t.paper_id.clone(), t.page_index))
        else {
            return;
        };
        let Some(mut paper) = self.find_paper_clone(&paper_id) else { return };
        let now = now_millis();
        let ann = build_annotation_snapshot(&paper, page_index, kind, color_hex, clean, comment, now, self.next_seq());
        paper.pdf_annotations.push(ann);
        paper.updated_at = now;
        normalize_paper(&mut paper);
        let writeback_note = if write_back_pdf {
            self.try_writeback_pdf_annotations(tab_id, &paper)
        } else {
            String::new()
        };
        self.upsert_paper_quiet(paper);
        self.flush_and_rebuild();
        self.sync_reader_tab_annotations(tab_id, &paper_id);
        fx.toast = Some(format!("已创建阅读批注并落盘 SQLite{writeback_note}"));
    }

    /// 若当前打开了磁盘上的真实 PDF，调用 `PdfDocument::write_annotations` 写回 PDF 文件。
    fn try_writeback_pdf_annotations(&mut self, tab_id: &str, paper: &PaperSnapshot) -> String {
        let Some(LoadedReaderDoc::Pdf(pdf, Some(path))) = self.open_docs.get(tab_id) else {
            return String::new();
        };
        let reader_anns: Vec<ReaderAnnotation> = paper.pdf_annotations.iter().map(to_reader_annotation).collect();
        match pdf.write_annotations(&reader_anns, true) {
            Ok(summary) => {
                if std::fs::write(path, &summary.bytes).is_ok() {
                    format!("（已写回 PDF {} 条）", summary.written)
                } else {
                    "（PDF 写回磁盘失败，已保留在库内）".into()
                }
            }
            Err(_) => "（PDF 写回跳过，已保留在库内）".into(),
        }
    }

    /// 将选中段落或批注一键摘录进当前文献笔记（追加至首条笔记或新建独立关联笔记）。
    fn reader_excerpt_to_note(
        &mut self,
        paper_id: &PaperId,
        text: &str,
        comment: &str,
        create_new_note: bool,
        fx: &mut DispatchEffects,
    ) {
        let clean = text.trim();
        if clean.is_empty() {
            return;
        }
        let snippet = if comment.trim().is_empty() {
            format!("> {clean}\n")
        } else {
            format!("> {clean}\n\n{}\n", comment.trim())
        };
        let now = now_millis();
        let existing = (!create_new_note).then(|| {
            self.workspace_ref().notes.iter()
                .find(|n| n.deleted_at.is_none() && n.paper_id == paper_id.as_str())
                .cloned()
        }).flatten();
        let note = if let Some(mut old) = existing {
            if !old.content.is_empty() && !old.content.ends_with('\n') {
                old.content.push('\n');
            }
            old.content.push('\n');
            old.content.push_str(&snippet);
            old.updated_at = now;
            old
        } else {
            NoteSnapshot {
                id: format!("note_ex_{now}_{}", self.next_seq()),
                paper_id: paper_id.as_str().to_owned(),
                source_library_id: None, zotero_key: None,
                title: "阅读摘录笔记".into(), content: snippet, format: "markdown".into(),
                source_markdown: None, source_html: None, source_meta: None, assets: None,
                created_at: now, updated_at: now, deleted_at: None,
            }
        };
        self.upsert_note_quiet(note);
        self.flush_and_rebuild();
        fx.toast = Some(if create_new_note { "已新建摘录关联笔记" } else { "已追加摘录到阅读笔记" }.into());
    }

    /// 调用可注入的纯 Rust 翻译客户端翻译选中段落并写回阅读器浮窗状态。
    fn reader_translate_selection(
        &mut self,
        tab_id: &str,
        text: &str,
        target_lang: &str,
        api_key: &str,
        fx: &mut DispatchEffects,
    ) {
        let req = TranslateRequest {
            text: text.to_owned(),
            target_lang: target_lang.to_owned(),
            api_key: api_key.to_owned(),
        };
        match self.translate_client.translate(&req) {
            Ok(translated) => {
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.translate_result = translated;
                    tab.translate_status = "翻译完成".into();
                }
                fx.toast = Some("划词翻译完成".into());
            }
            Err(err) => {
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.translate_status = err.clone();
                }
                self.push_issue("warn", err);
            }
        }
    }

    /// 触发 `litboard-ocr` 识别当前页或全文并写入 `FulltextStore` 刷新全文检索可用性。
    fn reader_run_ocr(&mut self, tab_id: &str, full_document: bool, fx: &mut DispatchEffects) {
        let Some((paper_id, page_idx, page_count, zoom_pct)) = self
            .view.reader_tabs.iter().find(|t| t.id == tab_id)
            .map(|t| (t.paper_id.clone(), t.page_index, t.page_count.max(1), t.zoom_pct))
        else {
            return;
        };
        let pages_to_ocr: Vec<usize> = if full_document { (0..page_count).collect() } else { vec![page_idx] };
        let token = OcrCancelToken::new();
        self.ocr_cancel_token = Some(token.clone());
        let att_id = AttachmentId::new(format!("att_ocr_{}", paper_id.as_str())).expect("att id");
        let identity = OcrAttachmentIdentity::new(paper_id.clone(), att_id, format!("fp_{}", paper_id.as_str()));
        let engine = DynOcrEngine(Arc::clone(&self.ocr_engine));
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let mut last_pct = 0u8;
        let batch = run_ocr_batch(
            identity,
            &pages_to_ocr,
            &engine,
            |idx| render_doc_raw_bitmap(doc, idx, zoom_pct),
            |p| { last_pct = ((p.done * 100) / p.total.max(1)) as u8; },
            &token,
        );
        self.ocr_cancel_token = None;
        if batch.cancelled {
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.ocr_running = false;
                tab.ocr_status = "OCR 已取消".into();
            }
            return;
        }
        let merged = merge_ocr_into_pages(&[], page_count, &batch.pages);
        let payload = OcrFulltextPayload::new(batch.identity, merged);
        if self.fulltext.is_none() {
            self.fulltext = FulltextStore::open_in_memory().ok().map(|s| Arc::new(SharedFulltextStore::new(s)));
        }
        let mut status = format!("OCR 完成（{} 页）", batch.pages.len());
        if let Some(shared) = &self.fulltext {
            if let Err(err) = shared.with_store(|store| write_ocr_payload_to_store(store, &payload, now_millis())) {
                status = format!("OCR 索引回写失败：{err}");
                self.push_issue("error", status.clone());
            } else {
                status = format!("OCR 已识别 {} 页并写入全文检索", batch.pages.len());
            }
        }
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.ocr_running = false;
            tab.ocr_progress_pct = last_pct.max(100);
            tab.ocr_status = status.clone();
            if let Some(ocr_page) = batch.pages.get(&page_idx) && !ocr_page.trim().is_empty() && tab.page_text.trim().is_empty() {
                tab.page_text = ocr_page.clone();
            }
        }
        fx.toast = Some(status);
    }

    /// 取消正在执行的 OCR 任务。
    fn reader_cancel_ocr(&mut self, tab_id: &str, fx: &mut DispatchEffects) {
        if let Some(tok) = &self.ocr_cancel_token {
            tok.cancel();
        }
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.ocr_running = false;
            tab.ocr_status = "已取消 OCR 任务".into();
        }
        fx.toast = Some("已取消 OCR 任务".into());
    }

    /// 同步指定阅读标签页关联文献的批注投影列表。
    pub(crate) fn sync_reader_tab_annotations(&mut self, tab_id: &str, paper_id: &PaperId) {
        let anns = project_annotations_for_paper(self.workspace_ref(), paper_id);
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.annotations = anns;
        }
    }
}

/// 将 `Arc<dyn OcrEngine>` 适配为满足 `Sized` 约束的 `OcrEngine`。
struct DynOcrEngine(Arc<dyn OcrEngine>);

impl OcrEngine for DynOcrEngine {
    fn predict_page(&self, bitmap: &litboard_reader_core::PageBitmap) -> Result<String, litboard_ocr::OcrError> {
        self.0.predict_page(bitmap)
    }
}
