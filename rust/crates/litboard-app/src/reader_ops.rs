//! 交互式阅读器动作分发：PDFium 精准划词、框选 VLM 识公式、设置中心翻译、批注叠加与 OCR。

use crate::actions_library::now_millis;
use crate::reader_services::{
    TranslateClient, TranslateRequest, build_annotation_snapshot, crop_pdf_region_to_png,
    project_annotations_for_paper, project_page_ann_overlays, recognize_formula_vlm,
    render_doc_cpui_bitmap, render_doc_raw_bitmap, to_reader_annotation, translate_with_settings,
    translator_provider_label, write_ocr_payload_to_store,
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
    pub fn set_translate_client(&mut self, client: Arc<dyn TranslateClient>) { self.translate_client = client; }

    /// 注入自定义 OCR 引擎（用于真实 PaddleOCR 绑定或确定性测试桩）。
    pub fn set_ocr_engine(&mut self, engine: Arc<dyn OcrEngine>) { self.ocr_engine = engine; }

    /// 分发交互式阅读器全部动作。
    pub(crate) fn dispatch_reader(&mut self, action: ReaderAction, fx: &mut DispatchEffects) {
        match action {
            ReaderAction::SyncSettings { tab_id } => self.reader_sync_settings(&tab_id),
            ReaderAction::JumpToPage { tab_id, page_1based } => self.reader_jump_page(&tab_id, page_1based),
            ReaderAction::SearchInPage { tab_id, query } => self.reader_search_in_page(&tab_id, &query),
            ReaderAction::SetZoom { tab_id, zoom_pct } => self.reader_set_zoom(&tab_id, zoom_pct),
            ReaderAction::ToggleViewMode { tab_id, bitmap_mode } => if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.bitmap_mode = bitmap_mode; },
            ReaderAction::SelectRectOnPage { tab_id, norm_rect_bp } => self.reader_select_rect(&tab_id, norm_rect_bp, fx),
            ReaderAction::CropRecognizeFormula { tab_id, norm_rect_bp } => self.reader_crop_vlm(&tab_id, norm_rect_bp, fx),
            ReaderAction::ToggleAutoTranslate { tab_id, enabled } => self.reader_toggle_auto_translate(&tab_id, enabled),
            ReaderAction::CreateAnnotation { tab_id, kind, color_hex, text, comment, write_back_pdf } =>
                self.reader_create_annotation(&tab_id, &kind, color_hex, &text, &comment, write_back_pdf, fx),
            ReaderAction::ExcerptToNote { paper_id, text, comment, create_new_note } =>
                self.reader_excerpt_to_note(&paper_id, &text, &comment, create_new_note, fx),
            ReaderAction::TranslateSelection { tab_id, text, target_lang, api_key } =>
                self.reader_translate_selection(&tab_id, &text, &target_lang, &api_key, fx),
            ReaderAction::CopyText(text) => self.copy_text_effect("reader:copy", text, fx),
            ReaderAction::RunOcr { tab_id, full_document } => self.reader_run_ocr(&tab_id, full_document, fx),
            ReaderAction::CancelOcr { tab_id } => self.reader_cancel_ocr(&tab_id, fx),
        }
    }

    /// 将设置中心的翻译提供商、目标语种与自动翻译开关同步到阅读标签页。
    fn reader_sync_settings(&mut self, tab_id: &str) {
        let label = translator_provider_label(&self.settings.translator_provider);
        let lang = if self.settings.translator_target.starts_with("en") { "en" } else { "zh-CN" };
        let auto = self.settings.auto_translate;
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.translator_provider_label = label;
            tab.translate_target_lang = lang.to_owned();
            tab.auto_translate = auto;
            tab.settings_synced = true;
        }
    }

    /// 切换划词自动翻译开关并同步至应用设置。
    fn reader_toggle_auto_translate(&mut self, tab_id: &str, enabled: bool) {
        self.settings.auto_translate = enabled;
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.auto_translate = enabled;
        }
    }

    /// 在 PDF 画布上执行鼠标拖拽划词，同步选中文本、多行选区坐标，并在开启自动翻译时立即翻译。
    fn reader_select_rect(&mut self, tab_id: &str, norm_bp: [u16; 4], fx: &mut DispatchEffects) {
        let Some((page_idx, auto_tr, target_lang, api_key)) = self.view.reader_tabs.iter()
            .find(|t| t.id == tab_id)
            .map(|t| (t.page_index, t.auto_translate || self.settings.auto_translate, t.translate_target_lang.clone(), t.translate_api_key.clone()))
        else { return };
        let hit = self.open_docs.get(tab_id).and_then(|d| d.select_rect(page_idx, norm_bp));
        let Some((text, rects)) = hit else {
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { tab.selection_rects.clear(); }
            return;
        };
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.excerpt_text = text.clone();
            tab.selection_rects = rects;
        }
        if auto_tr {
            self.reader_translate_selection(tab_id, &text, &target_lang, &api_key, fx);
        }
    }

    /// 框选 PDF 页面区域裁剪高清 PNG，调用设置中心多模态 VLM 识别公式与图表。
    fn reader_crop_vlm(&mut self, tab_id: &str, norm_bp: [u16; 4], fx: &mut DispatchEffects) {
        let Some(page_idx) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.page_index) else { return };
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let cropped = crop_pdf_region_to_png(doc, page_idx, norm_bp);
        let (png, cw, ch) = match cropped {
            Ok(v) => v,
            Err(err) => { self.set_vlm_error(tab_id, err, fx); return; }
        };
        match recognize_formula_vlm(&png, &self.settings, self.credentials.as_ref()) {
            Ok((md, model_label)) => {
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.vlm_result = md;
                    tab.vlm_status = format!("识别完成（{cw}×{ch} PNG · {model_label}）");
                }
                fx.toast = Some("公式 / 图表 VLM 识别完成".into());
            }
            Err(err) => self.set_vlm_error(tab_id, err, fx),
        }
    }

    /// 写入 VLM 识别失败提示并记入问题中心。
    fn set_vlm_error(&mut self, tab_id: &str, err: String, fx: &mut DispatchEffects) {
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { tab.vlm_status = err.clone(); }
        self.push_issue("warn", err.clone());
        fx.toast = Some(err);
    }

    /// 跳转到指定 1 基页码并刷新位图、逻辑边界、批注叠加层与检索高亮矩形。
    fn reader_jump_page(&mut self, tab_id: &str, page_1based: usize) {
        let Some((paper_id, query, zoom)) = self.view.reader_tabs.iter().find(|t| t.id == tab_id)
            .map(|t| (t.paper_id.clone(), t.search_query.clone(), t.zoom_pct))
        else { return };
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let idx = page_1based.saturating_sub(1).min(doc.page_count().saturating_sub(1));
        let (bounds, text, hit_rects, bmp) = (
            doc.page_bounds(idx), doc.page_text(idx), doc.search_page_rects(idx, &query), render_doc_cpui_bitmap(doc, idx, zoom),
        );
        let overlays = self.workspace_ref().papers.iter().find(|p| p.id == paper_id)
            .map(|p| project_page_ann_overlays(p, idx)).unwrap_or_default();
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.page_index = idx; tab.page_bounds = bounds; tab.page_jump_input = (idx + 1).to_string();
            tab.page_text = text; tab.page_bitmap = bmp; tab.selection_rects.clear();
            tab.search_hit_rects = hit_rects; tab.page_ann_overlays = overlays;
        }
    }

    /// 在文档内执行检索并同时更新左侧摘要与当前页高亮矩形。
    fn reader_search_in_page(&mut self, tab_id: &str, query: &str) {
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        tab.search_query = query.to_owned();
        tab.search_hits = doc.search_hits(query);
        tab.search_hit_rects = doc.search_page_rects(tab.page_index, query);
    }

    /// 调整阅读器缩放比例（50–250%）并按新比例重绘当前页位图。
    fn reader_set_zoom(&mut self, tab_id: &str, zoom_pct: u16) {
        let clamped = zoom_pct.clamp(50, 250);
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        tab.zoom_pct = clamped;
        tab.page_bitmap = render_doc_cpui_bitmap(doc, tab.page_index, clamped);
    }

    /// 在当前页创建高亮/下划线/笔记批注（带真实选区坐标）并持久化到 SQLite（可选写回 PDF）。
    #[allow(clippy::too_many_arguments)]
    fn reader_create_annotation(&mut self, tab_id: &str, kind: &str, color_hex: u32, text: &str, comment: &str, write_back_pdf: bool, fx: &mut DispatchEffects) {
        let clean = text.trim();
        if clean.is_empty() { return; }
        let Some((paper_id, page_index, sel_rects)) = self.view.reader_tabs.iter()
            .find(|t| t.id == tab_id).map(|t| (t.paper_id.clone(), t.page_index, t.selection_rects.clone()))
        else { return };
        let Some(mut paper) = self.find_paper_clone(&paper_id) else { return };
        let now = now_millis();
        let ann = build_annotation_snapshot(&paper, page_index, kind, color_hex, clean, comment, sel_rects, now, self.next_seq());
        paper.pdf_annotations.push(ann);
        paper.updated_at = now;
        normalize_paper(&mut paper);
        let writeback_note = if write_back_pdf { self.try_writeback_pdf_annotations(tab_id, &paper) } else { String::new() };
        self.upsert_paper_quiet(paper);
        self.flush_and_rebuild();
        self.sync_reader_tab_annotations(tab_id, &paper_id);
        fx.toast = Some(format!("已创建阅读批注并落盘 SQLite{writeback_note}"));
    }

    /// 若当前打开了磁盘上的真实 PDF，调用 `PdfDocument::write_annotations` 写回 PDF 文件。
    fn try_writeback_pdf_annotations(&mut self, tab_id: &str, paper: &PaperSnapshot) -> String {
        let Some(LoadedReaderDoc::Pdf(pdf, Some(path))) = self.open_docs.get(tab_id) else { return String::new() };
        let reader_anns: Vec<ReaderAnnotation> = paper.pdf_annotations.iter().map(to_reader_annotation).collect();
        match pdf.write_annotations(&reader_anns, true) {
            Ok(summary) if std::fs::write(path, &summary.bytes).is_ok() => format!("（已写回 PDF {} 条）", summary.written),
            Ok(_) => "（PDF 写回磁盘失败，已保留在库内）".into(),
            Err(_) => "（PDF 写回跳过，已保留在库内）".into(),
        }
    }

    /// 将选中段落或批注一键摘录进当前文献笔记（追加至首条笔记或新建独立关联笔记）。
    fn reader_excerpt_to_note(&mut self, paper_id: &PaperId, text: &str, comment: &str, create_new_note: bool, fx: &mut DispatchEffects) {
        let clean = text.trim();
        if clean.is_empty() { return; }
        let snippet = if comment.trim().is_empty() { format!("> {clean}\n") } else { format!("> {clean}\n\n{}\n", comment.trim()) };
        let now = now_millis();
        let existing = (!create_new_note).then(|| self.workspace_ref().notes.iter()
            .find(|n| n.deleted_at.is_none() && n.paper_id == paper_id.as_str()).cloned()).flatten();
        let note = if let Some(mut old) = existing {
            if !old.content.is_empty() && !old.content.ends_with('\n') { old.content.push('\n'); }
            old.content.push('\n');
            old.content.push_str(&snippet);
            old.updated_at = now;
            old
        } else {
            NoteSnapshot {
                id: format!("note_ex_{now}_{}", self.next_seq()), paper_id: paper_id.as_str().to_owned(),
                source_library_id: None, zotero_key: None, title: "阅读摘录笔记".into(),
                content: snippet, format: "markdown".into(), source_markdown: None, source_html: None,
                source_meta: None, assets: None, created_at: now, updated_at: now, deleted_at: None,
            }
        };
        self.upsert_note_quiet(note);
        self.flush_and_rebuild();
        fx.toast = Some(if create_new_note { "已新建摘录关联笔记" } else { "已追加摘录到阅读笔记" }.into());
    }

    /// 调用设置中心打通的翻译服务（或测试注入客户端）翻译选中段落并写回状态。
    fn reader_translate_selection(&mut self, tab_id: &str, text: &str, target_lang: &str, api_key: &str, fx: &mut DispatchEffects) {
        let label = translator_provider_label(&self.settings.translator_provider);
        let result = if self.translate_client.is_default_ureq() {
            translate_with_settings(&self.settings, self.credentials.as_ref(), text, target_lang, api_key)
        } else {
            let req = TranslateRequest { text: text.to_owned(), target_lang: target_lang.to_owned(), api_key: api_key.to_owned() };
            self.translate_client.translate(&req).map(|t| (t, "翻译完成".into()))
        };
        match result {
            Ok((translated, status)) => {
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.translator_provider_label = label;
                    tab.translate_result = translated;
                    tab.translate_status = status;
                }
                fx.toast = Some("划词翻译完成".into());
            }
            Err(err) => {
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.translator_provider_label = label;
                    tab.translate_status = err.clone();
                }
                self.push_issue("warn", err);
            }
        }
    }

    /// 触发 `litboard-ocr` 识别当前页或全文并写入 `FulltextStore` 刷新全文检索可用性。
    fn reader_run_ocr(&mut self, tab_id: &str, full_document: bool, fx: &mut DispatchEffects) {
        let Some((paper_id, page_idx, page_count, zoom_pct)) = self.view.reader_tabs.iter()
            .find(|t| t.id == tab_id).map(|t| (t.paper_id.clone(), t.page_index, t.page_count.max(1), t.zoom_pct))
        else { return };
        let pages: Vec<usize> = if full_document { (0..page_count).collect() } else { vec![page_idx] };
        let token = OcrCancelToken::new();
        self.ocr_cancel_token = Some(token.clone());
        let att_id = AttachmentId::new(format!("att_ocr_{}", paper_id.as_str())).expect("att id");
        let identity = OcrAttachmentIdentity::new(paper_id, att_id, "fp_ocr");
        let engine = DynOcrEngine(Arc::clone(&self.ocr_engine));
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let mut last_pct = 0u8;
        let batch = run_ocr_batch(identity, &pages, &engine, |i| render_doc_raw_bitmap(doc, i, zoom_pct),
            |p| { last_pct = ((p.done * 100) / p.total.max(1)) as u8; }, &token);
        self.ocr_cancel_token = None;
        if batch.cancelled {
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { tab.ocr_running = false; tab.ocr_status = "OCR 已取消".into(); }
            return;
        }
        let payload = OcrFulltextPayload::new(batch.identity, merge_ocr_into_pages(&[], page_count, &batch.pages));
        if self.fulltext.is_none() {
            self.fulltext = FulltextStore::open_in_memory().ok().map(|s| Arc::new(SharedFulltextStore::new(s)));
        }
        let status = self.commit_ocr_payload(&payload, batch.pages.len());
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.ocr_running = false;
            tab.ocr_progress_pct = last_pct.max(100);
            tab.ocr_status = status.clone();
            if let Some(p) = batch.pages.get(&page_idx) && !p.trim().is_empty() && tab.page_text.trim().is_empty() { tab.page_text = p.clone(); }
        }
        fx.toast = Some(status);
    }

    /// 将 OCR 结果写入全文检索引擎并返回状态文案。
    fn commit_ocr_payload(&mut self, payload: &OcrFulltextPayload, pages_done: usize) -> String {
        if let Some(shared) = &self.fulltext {
            if let Err(err) = shared.with_store(|s| write_ocr_payload_to_store(s, payload, now_millis())) {
                let msg = format!("OCR 索引回写失败：{err}");
                self.push_issue("error", msg.clone());
                return msg;
            }
            return format!("OCR 已识别 {pages_done} 页并写入全文检索");
        }
        format!("OCR 完成（{pages_done} 页）")
    }

    /// 取消正在执行的 OCR 任务。
    fn reader_cancel_ocr(&mut self, tab_id: &str, fx: &mut DispatchEffects) {
        if let Some(tok) = &self.ocr_cancel_token { tok.cancel(); }
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { tab.ocr_running = false; tab.ocr_status = "已取消 OCR 任务".into(); }
        fx.toast = Some("已取消 OCR 任务".into());
    }

    /// 同步指定阅读标签页的批注列表与当前页叠加绘制矩形。
    pub(crate) fn sync_reader_tab_annotations(&mut self, tab_id: &str, paper_id: &PaperId) {
        let ws = self.workspace_ref();
        let anns = project_annotations_for_paper(ws, paper_id);
        let page_idx = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map_or(0, |t| t.page_index);
        let overlays = ws.papers.iter().find(|p| &p.id == paper_id)
            .map(|p| project_page_ann_overlays(p, page_idx)).unwrap_or_default();
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.annotations = anns;
            tab.page_ann_overlays = overlays;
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
