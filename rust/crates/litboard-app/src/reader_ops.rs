//! 交互式阅读器动作分发：划词与悬浮弹层、框选 VLM 识公式、连续滚动、两段式缩放、批注与 OCR。

use crate::actions_library::now_millis;
use crate::reader_services::{
    TranslateClient, build_annotation_snapshot,
    attachment_annotations, crop_pdf_region_to_png, fit_pdf_width, primary_attachment, project_all_page_ann_overlays,
    project_attachment_annotations, recognize_formula_vlm, to_reader_annotation,
};
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_model::{PaperSnapshot, normalize_paper};
use litboard_ocr::OcrEngine;
use litboard_types::PaperId;
use litboard_ui::ReaderAction;
use std::sync::Arc;

#[path = "reader_pdf_links.rs"] mod links;
#[path = "reader_translation.rs"]
mod translation;
#[path = "reader_embedded.rs"]
pub(crate) mod embedded;

impl AppState {
    /// 注入自定义翻译客户端（用于离线测试 Mock 或自定义翻译实现）。
    pub fn set_translate_client(&mut self, client: Arc<dyn TranslateClient>) { self.translate_client = client; }

    /// 注入自定义 OCR 引擎（用于真实 PaddleOCR 绑定或确定性测试桩）。
    pub fn set_ocr_engine(&mut self, engine: Arc<dyn OcrEngine>) { self.ocr_engine = engine; }

    /// 分发阅读器与工作台动作。
    pub(crate) fn dispatch_reader(&mut self, action: ReaderAction, fx: &mut DispatchEffects) {
        match action {
            ReaderAction::JumpToPage { tab_id, page_1based } => self.reader_jump_page(&tab_id, page_1based),
            ReaderAction::SyncCurrentPage { tab_id, page_index } => self.reader_sync_current_page(&tab_id, page_index),
            ReaderAction::EnsurePagesRendered { tab_id, pages } => self.reader_ensure_pages_rendered(&tab_id, &pages),
            ReaderAction::SettleZoom { tab_id, pages } => self.reader_settle_zoom(&tab_id, &pages),
            ReaderAction::SetZoom { tab_id, zoom_pct } => self.reader_set_zoom(&tab_id, zoom_pct),
            ReaderAction::FitWidth { tab_id } => self.reader_fit_width(&tab_id),
            ReaderAction::SyncViewport { tab_id, viewport_w_px, scale_x100 } => self.reader_sync_viewport(&tab_id, viewport_w_px, scale_x100),
            ReaderAction::OpenExternalReader { tab_id } => self.reader_open_external(&tab_id, fx),
            ReaderAction::SelectRectOnPage { tab_id, norm_rect_bp } => self.reader_select_rect(&tab_id, norm_rect_bp, fx),
            ReaderAction::CropRecognizeFormula { tab_id, norm_rect_bp } => self.reader_crop_vlm(&tab_id, None, norm_rect_bp, fx),
            ReaderAction::CropRecognizeFormulaOnPage { tab_id, page_index, norm_rect_bp } => self.reader_crop_vlm(&tab_id, Some(page_index), norm_rect_bp, fx),
            ReaderAction::CreateAnnotation { tab_id, kind, color_hex, text, comment, write_back_pdf } => self.reader_create_annotation(&tab_id, &kind, color_hex, &text, &comment, write_back_pdf, fx),
            ReaderAction::ExcerptToNote { paper_id, text, comment, create_new_note } => self.reader_excerpt_to_note(&paper_id, &text, &comment, create_new_note, fx),
            ReaderAction::AllAnnotationsToNote { tab_id } => self.reader_all_annotations_to_note(&tab_id, fx),
            ReaderAction::RequestExportNoteDocx { tab_id } => self.request_reader_pdf_word(&tab_id, false, fx),
            ReaderAction::RequestExportAnnotationsDocx { tab_id } => self.request_reader_pdf_word(&tab_id, true, fx),
            ReaderAction::ExportNoteDocxTo { tab_id, path } => self.reader_export_note_docx(&tab_id, &path, fx),
            ReaderAction::TranslateSelection { tab_id, text, target_lang, api_key } => self.reader_translate_selection(&tab_id, &text, &target_lang, &api_key, fx),
            ReaderAction::ToggleAutoTranslate { enabled, .. } => self.reader_toggle_auto_translate(enabled, fx),
            ReaderAction::CopyText(text) => self.copy_text_effect("reader:copy", text, fx),
            ReaderAction::RunOcr { tab_id, full_document } => self.reader_run_ocr(&tab_id, full_document, fx),
            ReaderAction::CancelOcr { tab_id } => self.reader_cancel_ocr(&tab_id, fx),
            ReaderAction::PollReaderJobs => fx.toast = self.poll_reader_jobs(),
            other => self.dispatch_reader_toggles(other, fx),
        }
    }

    /// 分发阅读偏好、链接和查找动作。
    fn dispatch_reader_toggles(&mut self, action: ReaderAction, fx: &mut DispatchEffects) {
        match action {
            ReaderAction::SelectTextStream { tab_id, page_index, start_norm_bp, end_norm_bp, finalize } => {
                self.reader_select_stream(&tab_id, page_index, (start_norm_bp, end_norm_bp), finalize, fx);
            }
            ReaderAction::FollowPdfLink { tab_id, page_index, link_index } => self.follow_pdf_link(&tab_id, page_index, link_index, fx),
            ReaderAction::SearchInPage { tab_id, query } => self.reader_search_in_page(&tab_id, &query),
            ReaderAction::SyncSettings { tab_id } => self.reader_sync_settings(&tab_id),
            ReaderAction::SavePdfScroll { tab_id } => self.save_pdf_scroll(&tab_id),
            ReaderAction::TranslateFrom { tab_id, source, target_lang, api_key } => self.reader_translate_from(&tab_id, source, &target_lang, &api_key, fx),
            ReaderAction::ConfirmEmbeddedAnnotations { tab_id, import } => self.confirm_embedded_annotations(&tab_id, import, fx),
            ReaderAction::StepFind { tab_id, forward } => self.step_reader_find(&tab_id, forward),
            ReaderAction::ToggleViewMode { tab_id, bitmap_mode } => if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.bitmap_mode = bitmap_mode; },
            ReaderAction::RotateClockwise { tab_id } => self.change_pdf_layout(&tab_id, true),
            ReaderAction::CyclePaperTheme { tab_id } => { if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.paper_theme = t.paper_theme.next(); t.page_bitmaps.clear(); t.page_bitmap_lru.clear(); } self.refresh_reader_tab_visuals(&tab_id); }
            ReaderAction::ToggleSpreadMode { tab_id } => self.change_pdf_layout(&tab_id, false),
            ReaderAction::DismissOcrBanner { tab_id } => if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.ocr_banner_dismissed = true; },
            _ => {}
        }
    }

    /// 旋转或重排后保存当前附件位置。
    fn change_pdf_layout(&mut self, tab_id: &str, rotate: bool) {
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id && t.kind == "PDF" && t.page_count > 0) else { return };
        let (rotation, spread) = if rotate { ((tab.rotation_deg + 90) % 360, tab.spread_two_page) } else { (tab.rotation_deg, !tab.spread_two_page) };
        tab.reflow_pdf(tab.zoom_pct, rotation, spread);
        tab.page_bitmaps.clear();
        tab.pdf_pages.clear();
        tab.page_bitmap_lru.clear();
        self.after_reader_page_changed(tab_id);
    }

    /// 标记已同步并投影翻译偏好。
    fn reader_sync_settings(&mut self, tab_id: &str) {
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { tab.settings_synced = true; }
        self.sync_reader_translation_config();
    }

    /// 按阅读流起止点连续划词（拖拽过程毫秒级实时高亮，松手定稿后打开悬浮弹层并按需后台翻译）。
    fn reader_select_stream(&mut self, tab_id: &str, page_index: usize, (start, end): ([u16; 2], [u16; 2]), finalize: bool, fx: &mut DispatchEffects) {
        let selection = self.open_docs.get(tab_id).and_then(|doc| doc.select_stream(page_index, start, end));
        self.apply_reader_selection(tab_id, page_index, selection, finalize, fx);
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
            .map(|t| (self.settings.auto_translate, t.translate_target_lang.clone(), t.translate_api_key.clone()))
        else { return };
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.invalidate_translation(); }
        let Some((text, rects)) = res else {
            if finalize && let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                t.selection_rects.clear(); (t.popover.open, t.popover.note_open) = (false, false);
            }
            return;
        };
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            (t.excerpt_text, t.selection_rects, t.selection_page_index) = (text, rects, page_idx);
            if finalize {
                (t.popover.open, t.popover.page_index, t.popover.note_open) = (true, page_idx, false);
            }
        }
        if finalize && auto_tr { self.reader_translate_from(tab_id, litboard_ui::reader_types::ReaderTranslationSource::Popover, &lang, &key, fx); }
    }

    /// 框选 PDF 页面区域裁剪高清 PNG，调用设置中心多模态 VLM 识别公式与图表。
    fn reader_crop_vlm(&mut self, tab_id: &str, page: Option<usize>, norm_bp: [u16; 4], fx: &mut DispatchEffects) {
        let Some(page_idx) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| page.unwrap_or(t.page_index)) else { return };
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let (png, cw, ch) = match crop_pdf_region_to_png(doc, page_idx, norm_bp) { Ok(v) => v, Err(err) => { self.set_vlm_error(tab_id, err, fx); return; } };
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) { t.invalidate_translation(); }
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
            t.source_focus = None;
            t.pending_pdf_link = None;
            t.pending_pdf_scroll = None;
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
            if need_fit {
                t.zoom_pct = fit_pdf_width(t);
                t.fit_width_applied = true;
            }
            if need_fit || dpr_changed { t.page_bitmaps.clear(); t.page_bitmap_lru.clear(); }
            (need_fit, dpr_changed)
        }) else { return };
        if need_fit || dpr_changed { self.refresh_reader_tab_visuals(tab_id); }
    }

    /// 贴合旋转后的页面宽度。
    fn reader_fit_width(&mut self, tab_id: &str) {
        let Some(zoom) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(fit_pdf_width) else { return };
        self.reader_set_zoom(tab_id, zoom);
    }

    /// 缩放后重绘并保存阅读位置。
    fn reader_set_zoom(&mut self, tab_id: &str, zoom_pct: u16) {
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.reflow_pdf(zoom_pct.clamp(50, 300), tab.rotation_deg, tab.spread_two_page);
            (tab.fit_width_applied, tab.zoom_dirty_at) = (true, None);
            tab.page_bitmaps.clear();
            tab.page_bitmap_lru.clear();
        }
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
        if !self.persist_paper_action(paper, fx) { return; }
        let note = if write_back_pdf && let Some(saved) = self.find_paper_clone(&paper_id) {
            self.try_writeback_pdf_annotations(tab_id, &saved)
        } else { String::new() };
        self.sync_reader_tab_annotations(tab_id, &paper_id);
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            (tab.popover.open, tab.popover.note_open) = (false, false);
            tab.invalidate_translation();
            tab.selection_rects.clear();
        }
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

    /// 将摘录写入选中的笔记或新建笔记。
    fn reader_excerpt_to_note(&mut self, paper_id: &PaperId, text: &str, comment: &str, create_new_note: bool, fx: &mut DispatchEffects) {
        let clean = text.trim();
        if clean.is_empty() { return; }
        let Some(snippet) = self.reader_excerpt_block(paper_id, clean, comment) else { return };
        if self.append_reader_block(paper_id, None, snippet, "阅读摘录笔记".into(), create_new_note, fx) {
            fx.toast = Some(if create_new_note { "已新建摘录关联笔记" } else { "已追加摘录到阅读笔记" }.into());
        }
    }

    /// 重建当前附件的批注和叠加层。
    pub(crate) fn sync_reader_tab_annotations(&mut self, tab_id: &str, paper_id: &PaperId) {
        let Some(t) = self.view.reader_tabs.iter().find(|t| t.id == tab_id && &t.paper_id == paper_id) else { return };
        let paper = self.workspace_ref().papers.iter().find(|p| &p.id == paper_id);
        let (anns, all_map) = paper.map(|p| (project_attachment_annotations(p, &t.attachment_id), project_all_page_ann_overlays(p, &t.attachment_id))).unwrap_or_default();
        let epub_marks = match (paper, self.open_docs.get(tab_id), self.view.reader_workbench.epub_views.get(tab_id)) {
            (Some(paper), Some(LoadedReaderDoc::Epub(doc)), Some(view)) if view.annotations != anns => {
                Some(crate::epub_ops::selection::annotation_paragraphs(doc, paper, &t.attachment_id))
            }
            _ => None,
        };
        if let Some(view) = self.view.reader_workbench.epub_views.get_mut(tab_id) {
            view.annotations = anns.clone();
            if let Some(marks) = epub_marks { view.annotation_paragraphs = marks; }
        }
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            t.page_ann_overlays = all_map.get(&t.page_index).cloned().unwrap_or_default();
            let previous = std::mem::replace(&mut t.page_ann_overlays_map, all_map);
            t.annotations = anns;
            crate::tools_bridge::reader_render::surface::refresh_images(t, &previous, self.config_dir.as_deref());
        }
    }
}
