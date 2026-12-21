//! 交互式阅读器动作分发：划词、框选 VLM 识公式、工具栏控制、批注汇总与 OCR。

use crate::actions_library::now_millis;
use crate::reader_services::{
    TranslateClient, TranslateRequest, build_annotation_snapshot, compute_fit_width_zoom,
    crop_pdf_region_to_png, project_annotations_for_paper, project_page_ann_overlays,
    recognize_formula_vlm, render_doc_raw_bitmap, to_reader_annotation, translate_with_settings,
    translator_provider_label, write_ocr_payload_to_store,
};
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_model::{NoteSnapshot, PaperSnapshot, normalize_paper};
use litboard_ocr::{OcrAttachmentIdentity, OcrCancelToken, OcrEngine, OcrFulltextPayload, merge_ocr_into_pages, run_ocr_batch};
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
            ReaderAction::RotateClockwise { tab_id } => { if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.rotation_deg = (t.rotation_deg + 90) % 360; } self.refresh_reader_tab_visuals(&tab_id); }
            ReaderAction::CyclePaperTheme { tab_id } => { if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.paper_theme = t.paper_theme.next(); } self.refresh_reader_tab_visuals(&tab_id); }
            ReaderAction::FitWidth { tab_id } => self.reader_fit_width(&tab_id),
            ReaderAction::SyncViewport { tab_id, viewport_w_px, scale_x100 } => self.reader_sync_viewport(&tab_id, viewport_w_px, scale_x100),
            ReaderAction::ToggleSpreadMode { tab_id } => { if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.spread_two_page = !t.spread_two_page; } self.refresh_reader_tab_visuals(&tab_id); }
            ReaderAction::OpenExternalReader { tab_id } => self.reader_open_external(&tab_id, fx),
            ReaderAction::DismissOcrBanner { tab_id } => if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.ocr_banner_dismissed = true; },
            ReaderAction::SelectTextStream { tab_id, start_norm_bp, end_norm_bp, finalize } => self.reader_select_stream(&tab_id, start_norm_bp, end_norm_bp, finalize, fx),
            ReaderAction::SelectRectOnPage { tab_id, norm_rect_bp } => self.reader_select_rect(&tab_id, norm_rect_bp, fx),
            ReaderAction::CropRecognizeFormula { tab_id, norm_rect_bp } => self.reader_crop_vlm(&tab_id, norm_rect_bp, fx),
            ReaderAction::ToggleAutoTranslate { tab_id, enabled } => { self.settings.auto_translate = enabled; if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.auto_translate = enabled; } }
            ReaderAction::CreateAnnotation { tab_id, kind, color_hex, text, comment, write_back_pdf } => self.reader_create_annotation(&tab_id, &kind, color_hex, &text, &comment, write_back_pdf, fx),
            ReaderAction::ExcerptToNote { paper_id, text, comment, create_new_note } => self.reader_excerpt_to_note(&paper_id, &text, &comment, create_new_note, fx),
            ReaderAction::AllAnnotationsToNote { tab_id } => self.reader_all_annotations_to_note(&tab_id, fx),
            ReaderAction::RequestExportNoteDocx { tab_id } => { fx.open_note_docx_tab_id = Some(tab_id); }
            ReaderAction::ExportNoteDocxTo { tab_id, path } => self.reader_export_note_docx(&tab_id, &path, fx),
            ReaderAction::TranslateSelection { tab_id, text, target_lang, api_key } => self.reader_translate_selection(&tab_id, &text, &target_lang, &api_key, fx),
            ReaderAction::CopyText(text) => self.copy_text_effect("reader:copy", text, fx),
            ReaderAction::RunOcr { tab_id, full_document } => self.reader_run_ocr(&tab_id, full_document, fx),
            ReaderAction::CancelOcr { tab_id } => self.reader_cancel_ocr(&tab_id, fx),
        }
    }

    /// 同步设置中心的翻译配置到阅读标签页，并首次恢复阅读进度与最近阅读记录。
    fn reader_sync_settings(&mut self, tab_id: &str) {
        let label = translator_provider_label(&self.settings.translator_provider);
        let lang = if self.settings.translator_target.starts_with("en") { "en" } else { "zh-CN" };
        let auto = self.settings.auto_translate;
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            (tab.translator_provider_label, tab.translate_target_lang, tab.auto_translate, tab.settings_synced) = (label, lang.to_owned(), auto, true);
        }
        self.restore_readpos_and_touch_recent(tab_id);
    }

    /// 按阅读流起止点连续划词（拖拽过程毫秒级实时高亮，松手定稿后才按需后台翻译）。
    fn reader_select_stream(&mut self, tab_id: &str, start_bp: [u16; 2], end_bp: [u16; 2], finalize: bool, fx: &mut DispatchEffects) {
        let page_idx = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.page_index);
        let res = page_idx.and_then(|idx| self.open_docs.get(tab_id)?.select_stream(idx, start_bp, end_bp));
        self.apply_reader_selection(tab_id, res, finalize, fx);
    }

    /// 在 PDF 画布上执行矩形区域划词并同步选中文本与多行选区坐标。
    fn reader_select_rect(&mut self, tab_id: &str, norm_bp: [u16; 4], fx: &mut DispatchEffects) {
        let page_idx = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.page_index);
        let res = page_idx.and_then(|idx| self.open_docs.get(tab_id)?.select_rect(idx, norm_bp));
        self.apply_reader_selection(tab_id, res, true, fx);
    }

    /// 将划词结果写回阅读标签页，并在定稿且开启自动翻译时触发后台翻译。
    fn apply_reader_selection(&mut self, tab_id: &str, res: Option<(String, Vec<[f64; 4]>)>, finalize: bool, fx: &mut DispatchEffects) {
        let Some((auto_tr, lang, key)) = self.view.reader_tabs.iter().find(|t| t.id == tab_id)
            .map(|t| (t.auto_translate || self.settings.auto_translate, t.translate_target_lang.clone(), t.translate_api_key.clone()))
        else { return };
        let Some((text, rects)) = res else {
            if finalize && let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { tab.selection_rects.clear(); }
            return;
        };
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (tab.excerpt_text, tab.selection_rects) = (text.clone(), rects); }
        if finalize && auto_tr { self.reader_translate_selection(tab_id, &text, &lang, &key, fx); }
    }

    /// 框选 PDF 页面区域裁剪高清 PNG，调用设置中心多模态 VLM 识别公式与图表。
    fn reader_crop_vlm(&mut self, tab_id: &str, norm_bp: [u16; 4], fx: &mut DispatchEffects) {
        let Some(page_idx) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.page_index) else { return };
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let (png, cw, ch) = match crop_pdf_region_to_png(doc, page_idx, norm_bp) { Ok(v) => v, Err(err) => { self.set_vlm_error(tab_id, err, fx); return; } };
        match recognize_formula_vlm(&png, &self.settings, self.credentials.as_ref()) {
            Ok((md, model_label)) => {
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (tab.vlm_result, tab.vlm_status) = (md, format!("识别完成（{cw}×{ch} PNG · {model_label}）")); }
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

    /// 跳转到指定 1 基页码、刷新位图与叠层并持久化阅读进度。
    fn reader_jump_page(&mut self, tab_id: &str, page_1based: usize) {
        let Some(count) = self.open_docs.get(tab_id).map(LoadedReaderDoc::page_count) else { return };
        let idx = page_1based.saturating_sub(1).min(count.saturating_sub(1));
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            (tab.page_index, tab.page_jump_input) = (idx, (idx + 1).to_string());
        }
        self.after_reader_page_changed(tab_id);
    }

    /// 在文档内执行检索并同时更新左侧摘要与当前页高亮矩形。
    fn reader_search_in_page(&mut self, tab_id: &str, query: &str) {
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        (tab.search_query, tab.search_hits, tab.search_hit_rects) = (query.to_owned(), doc.search_hits(query), doc.search_page_rects(tab.page_index, query));
    }

    /// 同步视口宽度与显示器缩放倍率，并在首次进入且未恢复历史缩放时自动适合宽度。
    fn reader_sync_viewport(&mut self, tab_id: &str, viewport_w_px: u16, scale_x100: u16) {
        let clamped_dpr = scale_x100.clamp(100, 250);
        let Some((need_fit, dpr_changed)) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id).map(|t| {
            let dpr_changed = t.render_dpr_x100 != clamped_dpr;
            (t.viewport_w_px, t.render_dpr_x100) = (viewport_w_px, clamped_dpr);
            let need_fit = !t.fit_width_applied && viewport_w_px >= 200;
            if need_fit { (t.zoom_pct, t.fit_width_applied) = (compute_fit_width_zoom(viewport_w_px, t.page_bounds, t.spread_two_page), true); }
            (need_fit, dpr_changed)
        }) else { return };
        if need_fit || dpr_changed { self.refresh_reader_tab_visuals(tab_id); }
    }

    /// 计算并应用贴合当前中间阅读视口宽度的缩放比例。
    fn reader_fit_width(&mut self, tab_id: &str) {
        let Some(zoom) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| compute_fit_width_zoom(t.viewport_w_px, t.page_bounds, t.spread_two_page)) else { return };
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { tab.fit_width_applied = true; }
        self.reader_set_zoom(tab_id, zoom);
    }

    /// 调整阅读器缩放比例（50–300%）、重绘页面并持久化阅读进度。
    fn reader_set_zoom(&mut self, tab_id: &str, zoom_pct: u16) {
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (tab.zoom_pct, tab.fit_width_applied) = (zoom_pct.clamp(50, 300), true); }
        self.after_reader_page_changed(tab_id);
    }

    /// 在当前页创建高亮/下划线/笔记批注并持久化到 SQLite（可选写回 PDF）。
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

    /// 调用设置中心翻译服务（桌面活窗口下走后台非阻塞线程，绝不卡主线程）。
    fn reader_translate_selection(&mut self, tab_id: &str, text: &str, target_lang: &str, api_key: &str, fx: &mut DispatchEffects) {
        let label = translator_provider_label(&self.settings.translator_provider);
        let live_waker = self.settings_rt.bg.waker.as_ref().and_then(|s| s.lock().ok()?.as_ref().map(|_| ())).is_some();
        if self.translate_client.is_default_ureq() && live_waker {
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                (tab.translator_provider_label, tab.translate_status) = (label.clone(), "正在后台翻译…".into());
            }
            let (cfg, cfg_dir, tid, txt, lang, key) = (self.settings.clone(), self.settings_rt.config_dir.clone(), tab_id.to_owned(), text.to_owned(), target_lang.to_owned(), api_key.to_owned());
            self.settings_rt.bg.spawn(move |_| {
                let creds = crate::cred_vault::ProtectedFileCredentialStore::open(&cfg_dir);
                let result = translate_with_settings(&cfg, &creds, &txt, &lang, &key);
                crate::settings_bg::BgJobResult::ReaderTranslateDone { tab_id: tid, provider_label: label, result }
            });
            return;
        }
        let result = if self.translate_client.is_default_ureq() {
            translate_with_settings(&self.settings, self.credentials.as_ref(), text, target_lang, api_key)
        } else {
            let req = TranslateRequest { text: text.to_owned(), target_lang: target_lang.to_owned(), api_key: api_key.to_owned() };
            self.translate_client.translate(&req).map(|t| (t, "翻译完成".into()))
        };
        self.apply_reader_translate_result(tab_id, &label, result, fx);
    }

    /// 将划词翻译结果写回指定阅读标签页并提示状态。
    pub(crate) fn apply_reader_translate_result(&mut self, tab_id: &str, label: &str, result: Result<(String, String), String>, fx: &mut DispatchEffects) {
        match result {
            Ok((translated, status)) => {
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (tab.translator_provider_label, tab.translate_result, tab.translate_status) = (label.to_owned(), translated, status); }
                fx.toast = Some("划词翻译完成".into());
            }
            Err(err) => {
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (tab.translator_provider_label, tab.translate_status) = (label.to_owned(), err.clone()); }
                self.push_issue("warn", err);
            }
        }
    }

    /// 触发 `litboard-ocr` 识别当前页或全文、回写全文索引并清除扫描件横幅。
    fn reader_run_ocr(&mut self, tab_id: &str, full_document: bool, fx: &mut DispatchEffects) {
        let Some((paper_id, page_idx, page_count, zoom_pct)) = self.view.reader_tabs.iter()
            .find(|t| t.id == tab_id).map(|t| (t.paper_id.clone(), t.page_index, t.page_count.max(1), t.zoom_pct))
        else { return };
        let pages: Vec<usize> = if full_document { (0..page_count).collect() } else { vec![page_idx] };
        let token = OcrCancelToken::new();
        self.ocr_cancel_token = Some(token.clone());
        let att_id = AttachmentId::new(format!("att_ocr_{}", paper_id.as_str())).expect("att id");
        let (engine, Some(doc)) = (DynOcrEngine(Arc::clone(&self.ocr_engine)), self.open_docs.get(tab_id)) else { return };
        let mut last_pct = 0u8;
        let batch = run_ocr_batch(OcrAttachmentIdentity::new(paper_id, att_id, "fp_ocr"), &pages, &engine,
            |i| render_doc_raw_bitmap(doc, i, zoom_pct), |p| { last_pct = ((p.done * 100) / p.total.max(1)) as u8; }, &token);
        self.ocr_cancel_token = None;
        if batch.cancelled {
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (tab.ocr_running, tab.ocr_status) = (false, "OCR 已取消".into()); }
            return;
        }
        let payload = OcrFulltextPayload::new(batch.identity, merge_ocr_into_pages(&[], page_count, &batch.pages));
        if self.fulltext.is_none() { self.fulltext = FulltextStore::open_in_memory().ok().map(|s| Arc::new(SharedFulltextStore::new(s))); }
        let status = self.commit_ocr_payload(&payload, batch.pages.len());
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            (tab.ocr_running, tab.ocr_progress_pct, tab.ocr_status, tab.is_scanned_no_text) = (false, last_pct.max(100), status.clone(), false);
            if let Some(p) = batch.pages.get(&page_idx) && !p.trim().is_empty() { tab.page_text = p.clone(); }
        }
        fx.toast = Some(status);
    }

    /// 将 OCR 结果写入全文检索引擎并返回状态文案。
    fn commit_ocr_payload(&mut self, payload: &OcrFulltextPayload, pages_done: usize) -> String {
        let Some(shared) = &self.fulltext else { return format!("OCR 完成（{pages_done} 页）"); };
        match shared.with_store(|s| write_ocr_payload_to_store(s, payload, now_millis())) {
            Ok(_) => format!("OCR 已识别 {pages_done} 页并写入全文检索"),
            Err(err) => { let msg = format!("OCR 索引回写失败：{err}"); self.push_issue("error", msg.clone()); msg }
        }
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
        let overlays = ws.papers.iter().find(|p| &p.id == paper_id).map(|p| project_page_ann_overlays(p, page_idx)).unwrap_or_default();
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (tab.annotations, tab.page_ann_overlays) = (anns, overlays); }
    }
}

/// 将 `Arc<dyn OcrEngine>` 适配为满足 `Sized` 约束的 `OcrEngine`。
struct DynOcrEngine(Arc<dyn OcrEngine>);
impl OcrEngine for DynOcrEngine {
    fn predict_page(&self, bitmap: &litboard_reader_core::PageBitmap) -> Result<String, litboard_ocr::OcrError> { self.0.predict_page(bitmap) }
}
