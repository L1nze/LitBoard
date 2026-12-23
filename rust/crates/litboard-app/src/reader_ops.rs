//! 交互式阅读器动作分发：划词与悬浮弹层、框选 VLM 识公式、连续滚动、两段式缩放、批注与 OCR。

use crate::actions_library::now_millis;
use crate::reader_services::{
    TranslateClient, TranslateRequest, build_annotation_snapshot, compute_fit_width_zoom,
    attachment_annotations, crop_pdf_region_to_png, primary_attachment, project_all_page_ann_overlays,
    project_attachment_annotations, recognize_formula_vlm, to_reader_annotation,
    vlm::translate_selection, translator_provider_label,
};
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_model::{NoteSnapshot, PaperSnapshot, normalize_paper};
use litboard_ocr::OcrEngine;
use litboard_types::PaperId;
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
            ReaderAction::SyncCurrentPage { tab_id, page_index } => self.reader_sync_current_page(&tab_id, page_index),
            ReaderAction::EnsurePagesRendered { tab_id, pages } => self.reader_ensure_pages_rendered(&tab_id, &pages),
            ReaderAction::SettleZoom { tab_id, pages } => self.reader_settle_zoom(&tab_id, &pages),
            ReaderAction::SearchInPage { tab_id, query } => self.reader_search_in_page(&tab_id, &query),
            ReaderAction::SetZoom { tab_id, zoom_pct } => self.reader_set_zoom(&tab_id, zoom_pct),
            ReaderAction::FitWidth { tab_id } => self.reader_fit_width(&tab_id),
            ReaderAction::SyncViewport { tab_id, viewport_w_px, scale_x100 } => self.reader_sync_viewport(&tab_id, viewport_w_px, scale_x100),
            ReaderAction::OpenExternalReader { tab_id } => self.reader_open_external(&tab_id, fx),
            ReaderAction::SelectTextStream { tab_id, start_norm_bp, end_norm_bp, finalize } => self.reader_select_stream(&tab_id, start_norm_bp, end_norm_bp, finalize, fx),
            ReaderAction::SelectRectOnPage { tab_id, norm_rect_bp } => self.reader_select_rect(&tab_id, norm_rect_bp, fx),
            ReaderAction::CropRecognizeFormula { tab_id, norm_rect_bp } => self.reader_crop_vlm(&tab_id, norm_rect_bp, fx),
            ReaderAction::CreateAnnotation { tab_id, kind, color_hex, text, comment, write_back_pdf } => self.reader_create_annotation(&tab_id, &kind, color_hex, &text, &comment, write_back_pdf, fx),
            ReaderAction::ExcerptToNote { paper_id, text, comment, create_new_note } => self.reader_excerpt_to_note(&paper_id, &text, &comment, create_new_note, fx),
            ReaderAction::AllAnnotationsToNote { tab_id } => self.reader_all_annotations_to_note(&tab_id, fx),
            ReaderAction::RequestExportNoteDocx { tab_id } => { fx.open_note_docx_tab_id = Some(tab_id); }
            ReaderAction::ExportNoteDocxTo { tab_id, path } => self.reader_export_note_docx(&tab_id, &path, fx),
            ReaderAction::TranslateSelection { tab_id, text, target_lang, api_key } => self.reader_translate_selection(&tab_id, &text, &target_lang, &api_key, fx),
            ReaderAction::CopyText(text) => self.copy_text_effect("reader:copy", text, fx),
            ReaderAction::RunOcr { tab_id, full_document } => self.reader_run_ocr(&tab_id, full_document, fx),
            ReaderAction::CancelOcr { tab_id } => self.reader_cancel_ocr(&tab_id, fx),
            ReaderAction::PollReaderJobs => fx.toast = self.poll_reader_jobs(),
            other => self.dispatch_reader_toggles(other),
        }
    }

    /// 分发视图与查找动作。
    fn dispatch_reader_toggles(&mut self, action: ReaderAction) {
        match action {
            ReaderAction::StepFind { tab_id, forward } => self.step_reader_find(&tab_id, forward),
            ReaderAction::ToggleViewMode { tab_id, bitmap_mode } => if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.bitmap_mode = bitmap_mode; },
            ReaderAction::RotateClockwise { tab_id } => { if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.rotation_deg = (t.rotation_deg + 90) % 360; t.page_bitmaps.clear(); t.page_bitmap_lru.clear(); } self.refresh_reader_tab_visuals(&tab_id); }
            ReaderAction::CyclePaperTheme { tab_id } => { if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.paper_theme = t.paper_theme.next(); t.page_bitmaps.clear(); t.page_bitmap_lru.clear(); } self.refresh_reader_tab_visuals(&tab_id); }
            ReaderAction::ToggleSpreadMode { tab_id } => { if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.spread_two_page = !t.spread_two_page; if t.viewport_w_px >= 200 { t.zoom_pct = compute_fit_width_zoom(t.viewport_w_px, t.page_bounds, t.spread_two_page); t.page_bitmaps.clear(); t.page_bitmap_lru.clear(); } } self.refresh_reader_tab_visuals(&tab_id); }
            ReaderAction::DismissOcrBanner { tab_id } => if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.ocr_banner_dismissed = true; },
            ReaderAction::ToggleAutoTranslate { tab_id, enabled } => { self.settings.auto_translate = enabled; if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.auto_translate = enabled; } }
            _ => {}
        }
    }

    /// 同步阅读设置，异步文档自行恢复进度。
    fn reader_sync_settings(&mut self, tab_id: &str) {
        let (label, lang, auto) = (translator_provider_label(&self.settings.translator_provider), if self.settings.translator_target.starts_with("en") { "en" } else { "zh-CN" }, self.settings.auto_translate);
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (t.translator_provider_label, t.translate_target_lang, t.auto_translate, t.settings_synced) = (label, lang.to_owned(), auto, true); }
        if !self.pdf_jobs.contains_key(tab_id) { self.restore_readpos_and_touch_recent(tab_id); }
    }

    /// 按阅读流起止点连续划词（拖拽过程毫秒级实时高亮，松手定稿后打开悬浮弹层并按需后台翻译）。
    fn reader_select_stream(&mut self, tab_id: &str, start_bp: [u16; 2], end_bp: [u16; 2], finalize: bool, fx: &mut DispatchEffects) {
        let page_idx = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.selection_page_index);
        let res = page_idx.and_then(|idx| self.open_docs.get(tab_id)?.select_stream(idx, start_bp, end_bp));
        self.apply_reader_selection(tab_id, page_idx.unwrap_or(0), res, finalize, fx);
    }

    /// 在 PDF 画布上执行矩形区域划词并同步选中文本、多行选区坐标与悬浮弹层状态。
    fn reader_select_rect(&mut self, tab_id: &str, norm_bp: [u16; 4], fx: &mut DispatchEffects) {
        let page_idx = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.page_index).unwrap_or(0);
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            t.selection_page_index = page_idx;
            if t.popover.anchor_vp == [0.0, 0.0] { t.popover.anchor_vp = [f32::from(norm_bp[0]) / 10_000.0 * f32::from(t.viewport_w_px).max(600.0), f32::from(norm_bp[3]) / 10_000.0 * f32::from(t.viewport_h_px).max(500.0) + 12.0]; }
        }
        let res = self.open_docs.get(tab_id).and_then(|d| d.select_rect(page_idx, norm_bp));
        self.apply_reader_selection(tab_id, page_idx, res, true, fx);
    }

    /// 将划词结果写回阅读标签页，定稿命中时打开悬浮弹层并按需触发后台翻译。
    fn apply_reader_selection(&mut self, tab_id: &str, page_idx: usize, res: Option<(String, Vec<[f64; 4]>)>, finalize: bool, fx: &mut DispatchEffects) {
        let Some((auto_tr, lang, key)) = self.view.reader_tabs.iter().find(|t| t.id == tab_id)
            .map(|t| (t.auto_translate || self.settings.auto_translate, t.translate_target_lang.clone(), t.translate_api_key.clone()))
        else { return };
        let Some((text, rects)) = res else {
            if finalize && let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                t.selection_rects.clear(); (t.popover.open, t.popover.note_open) = (false, false);
            }
            return;
        };
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            (t.excerpt_text, t.selection_rects, t.selection_page_index) = (text.clone(), rects, page_idx);
            if finalize {
                (t.popover.open, t.popover.page_index, t.popover.note_open) = (true, page_idx, false);
                t.translate_result.clear(); t.translate_status.clear();
            }
        }
        if finalize && auto_tr { self.reader_translate_selection(tab_id, &text, &lang, &key, fx); }
    }

    /// 框选 PDF 页面区域裁剪高清 PNG，调用设置中心多模态 VLM 识别公式与图表。
    fn reader_crop_vlm(&mut self, tab_id: &str, norm_bp: [u16; 4], fx: &mut DispatchEffects) {
        let Some(page_idx) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.page_index) else { return };
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let (png, cw, ch) = match crop_pdf_region_to_png(doc, page_idx, norm_bp) { Ok(v) => v, Err(err) => { self.set_vlm_error(tab_id, err, fx); return; } };
        match recognize_formula_vlm(&png, &self.settings, self.credentials.as_ref()) {
            Ok((md, model_label)) => {
                if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (t.vlm_result, t.vlm_status) = (md, format!("识别完成（{cw}×{ch} PNG · {model_label}）")); }
                fx.toast = Some("公式 / 图表 VLM 识别完成".into());
            }
            Err(err) => self.set_vlm_error(tab_id, err, fx),
        }
    }

    /// 写入 VLM 识别失败提示并记入问题中心。
    fn set_vlm_error(&mut self, tab_id: &str, err: String, fx: &mut DispatchEffects) {
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.vlm_status = err.clone(); }
        self.push_issue("warn", err.clone()); fx.toast = Some(err);
    }

    /// 跳页后定位画布并保存进度。
    pub(crate) fn reader_jump_page(&mut self, tab_id: &str, page_1based: usize) {
        let Some(count) = self.open_docs.get(tab_id).map(LoadedReaderDoc::page_count) else {
            if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id && t.page_count == 0) {
                t.pending_scroll_to_page = Some(page_1based.saturating_sub(1));
            }
            return;
        };
        let idx = page_1based.saturating_sub(1).min(count.saturating_sub(1));
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            (t.page_index, t.page_jump_input, t.pending_scroll_to_page) = (idx, (idx + 1).to_string(), Some(idx));
        }
        self.locate_epub(tab_id, idx, "");
        self.after_reader_page_changed(tab_id);
    }

    /// 惰性填充当前页附近的缩略图。
    pub(crate) fn refresh_reader_thumbs(&mut self, tab_id: &str) {
        let Some(LoadedReaderDoc::Pdf(pdf, _)) = self.open_docs.get(tab_id) else { return };
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == tab_id) else { return };
        let Some(thumbs) = self.view.reader_workbench.sidebar_thumbs.get_mut(tab_id) else { return };
        for thumb in thumbs {
            let distance = thumb.page_index.abs_diff(tab.page_index);
            if distance > 12 { thumb.bitmap = None; }
            if distance <= 4 && thumb.bitmap.is_none() {
                thumb.bitmap = pdf.render_thumbnail(thumb.page_index, 96).ok()
                    .and_then(|b| cpui::Bitmap::from_rgba(b.width, b.height, b.rgba));
            }
        }
    }

    /// 按视口和屏幕倍率确定首次渲染尺寸。
    fn reader_sync_viewport(&mut self, tab_id: &str, viewport_w_px: u16, scale_x100: u16) {
        let clamped_dpr = scale_x100.clamp(100, 250);
        let Some((need_fit, dpr_changed)) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id).map(|t| {
            let dpr_changed = t.render_dpr_x100 != clamped_dpr || (t.viewport_w_px == 0 && t.page_bitmap.is_none());
            (t.viewport_w_px, t.render_dpr_x100) = (viewport_w_px, clamped_dpr);
            let need_fit = !t.fit_width_applied && viewport_w_px >= 200;
            if need_fit { (t.zoom_pct, t.fit_width_applied) = (compute_fit_width_zoom(viewport_w_px, t.page_bounds, t.spread_two_page), true); }
            if need_fit || dpr_changed { t.page_bitmaps.clear(); t.page_bitmap_lru.clear(); }
            (need_fit, dpr_changed)
        }) else { return };
        if need_fit || dpr_changed { self.refresh_reader_tab_visuals(tab_id); }
    }

    /// 计算并应用贴合当前中间阅读视口宽度的缩放比例。
    fn reader_fit_width(&mut self, tab_id: &str) {
        let Some(zoom) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| compute_fit_width_zoom(t.viewport_w_px, t.page_bounds, t.spread_two_page)) else { return };
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.fit_width_applied = true; }
        self.reader_set_zoom(tab_id, zoom);
    }

    /// 调整阅读器缩放比例（50–300%）、淘汰过期位图、重绘页面并持久化阅读进度。
    fn reader_set_zoom(&mut self, tab_id: &str, zoom_pct: u16) {
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (t.zoom_pct, t.fit_width_applied, t.zoom_dirty_at) = (zoom_pct.clamp(50, 300), true, None); t.page_bitmaps.clear(); t.page_bitmap_lru.clear(); }
        self.after_reader_page_changed(tab_id);
    }

    /// 将批注绑定到实际选区所在附件。
    #[allow(clippy::too_many_arguments)]
    fn reader_create_annotation(&mut self, tab_id: &str, kind: &str, color_hex: u32, text: &str, comment: &str, write_back_pdf: bool, fx: &mut DispatchEffects) {
        let clean = text.trim();
        if clean.is_empty() { return; }
        let Some((paper_id, att, page_index, sel_rects)) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| {
            let p = if t.popover.open { t.popover.page_index } else if !t.selection_rects.is_empty() { t.selection_page_index } else { t.page_index };
            (t.paper_id.clone(), t.attachment_id.clone(), p, t.selection_rects.clone())
        }) else { return };
        let Some(mut paper) = self.find_paper_clone(&paper_id) else { return };
        let now = now_millis();
        paper.pdf_annotations.push(build_annotation_snapshot(att, page_index, kind, color_hex, clean, comment, sel_rects, now, self.next_seq()));
        paper.updated_at = now; normalize_paper(&mut paper);
        let note = if write_back_pdf { self.try_writeback_pdf_annotations(tab_id, &paper) } else { String::new() };
        self.upsert_paper_quiet(paper); self.flush_and_rebuild(); self.sync_reader_tab_annotations(tab_id, &paper_id);
        fx.toast = Some(format!("已创建阅读批注并落盘 SQLite{note}"));
    }

    /// 仅将本标签附件批注写回源文件。
    fn try_writeback_pdf_annotations(&mut self, tab_id: &str, paper: &PaperSnapshot) -> String {
        let Some(LoadedReaderDoc::Pdf(pdf, Some(path))) = self.open_docs.get_mut(tab_id) else { return String::new() };
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == tab_id && t.paper_id == paper.id) else { return String::new() };
        let att = tab.attachment_id.as_str();
        if !paper.attachments.iter().any(|a| a.id.as_str() == att && std::path::Path::new(&a.path) == path) {
            return "（附件路径已变化，未写回 PDF）".into();
        }
        let anns: Vec<_> = attachment_annotations(paper, att).map(to_reader_annotation).collect();
        match pdf.save_attachment_annotations(path, att, primary_attachment(paper) == att, &anns) {
            Ok(n) => format!("（已写回 PDF {n} 条）"),
            Err(e) => format!("（PDF 写回失败，已保留在库内：{e}）"),
        }
    }

    /// 按实际来源生成或追加摘录。
    fn reader_excerpt_to_note(&mut self, paper_id: &PaperId, text: &str, comment: &str, create_new_note: bool, fx: &mut DispatchEffects) {
        let clean = text.trim();
        if clean.is_empty() { return; }
        let Some(snippet) = self.reader_excerpt_block(paper_id, clean, comment) else { return };
        let now = now_millis();
        let existing = (!create_new_note).then(|| self.workspace_ref().notes.iter().find(|n| n.deleted_at.is_none() && n.paper_id == paper_id.as_str()).cloned()).flatten();
        let note = if let Some(mut old) = existing {
            if !old.content.is_empty() && !old.content.ends_with('\n') { old.content.push('\n'); }
            old.content.push('\n'); old.content.push_str(&snippet); old.updated_at = now; old
        } else {
            NoteSnapshot { id: format!("note_ex_{now}_{}", self.next_seq()), paper_id: paper_id.as_str().to_owned(), source_library_id: None, zotero_key: None, title: "阅读摘录笔记".into(), content: snippet, format: "markdown".into(), source_markdown: None, source_html: None, source_meta: None, assets: None, created_at: now, updated_at: now, deleted_at: None }
        };
        self.upsert_note_quiet(note); self.flush_and_rebuild();
        fx.toast = Some(if create_new_note { "已新建摘录关联笔记" } else { "已追加摘录到阅读笔记" }.into());
    }

    /// 启动当前选区的翻译请求。
    fn reader_translate_selection(&mut self, tab_id: &str, text: &str, target_lang: &str, api_key: &str, fx: &mut DispatchEffects) {
        let mut label = translator_provider_label(&self.settings.translator_provider);
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            t.translate_result.clear();
            t.translate_target_lang = target_lang.to_owned();
        }
        let live_waker = self.settings_rt.bg.waker.as_ref().and_then(|s| s.lock().ok()?.as_ref().map(|_| ())).is_some();
        if self.translate_client.is_default_ureq() && live_waker {
            if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (t.translator_provider_label, t.translate_status) = (label.clone(), "正在后台翻译…".into()); }
            let (cfg, cfg_dir, tid, txt, lang, key) = (self.settings.clone(), self.settings_rt.config_dir.clone(), tab_id.to_owned(), text.to_owned(), target_lang.to_owned(), api_key.to_owned());
            self.settings_rt.bg.spawn(move |_| {
                let creds = crate::cred_vault::ProtectedFileCredentialStore::open(&cfg_dir);
                let result = translate_selection(&cfg, &creds, &txt, &lang, &key, &mut label);
                crate::settings_bg::BgJobResult::ReaderTranslateDone {
                    tab_id: tid, provider_label: label, result, selection: (txt, lang),
                }
            });
            return;
        }
        let result = if self.translate_client.is_default_ureq() { translate_selection(&self.settings, self.credentials.as_ref(), text, target_lang, api_key, &mut label) }
        else { self.translate_client.translate(&TranslateRequest { text: text.to_owned(), target_lang: target_lang.to_owned(), api_key: api_key.to_owned() }).map(|t| (t, "翻译完成".into())) };
        self.apply_reader_translate_result(tab_id, &label, result, fx);
    }

    /// 将划词翻译结果写回指定阅读标签页并提示状态。
    pub(crate) fn apply_reader_translate_result(&mut self, tab_id: &str, label: &str, result: Result<(String, String), String>, fx: &mut DispatchEffects) {
        match result {
            Ok((tr, st)) => { if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (t.translator_provider_label, t.translate_result, t.translate_status) = (label.to_owned(), tr, st); } fx.toast = Some("划词翻译完成".into()); }
            Err(err) => { if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { (t.translator_provider_label, t.translate_status) = (label.to_owned(), err.clone()); } self.push_issue("warn", err); }
        }
    }

    /// 重建当前附件的批注和叠加层。
    pub(crate) fn sync_reader_tab_annotations(&mut self, tab_id: &str, paper_id: &PaperId) {
        let Some(t) = self.view.reader_tabs.iter().find(|t| t.id == tab_id && &t.paper_id == paper_id) else { return };
        let paper = self.workspace_ref().papers.iter().find(|p| &p.id == paper_id);
        let (anns, all_map) = paper.map(|p| (project_attachment_annotations(p, &t.attachment_id), project_all_page_ann_overlays(p, &t.attachment_id))).unwrap_or_default();
        if let Some(view) = self.view.reader_workbench.epub_views.get_mut(tab_id) { view.annotations = anns.clone(); }
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            t.page_ann_overlays = all_map.get(&t.page_index).cloned().unwrap_or_default();
            (t.annotations, t.page_ann_overlays_map) = (anns, all_map);
        }
    }
}
