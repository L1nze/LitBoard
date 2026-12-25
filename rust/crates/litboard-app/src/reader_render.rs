//! 连接桌面事件循环与后台 PDF 渲染，按附件隔离缓存和阅读位置。
#![forbid(unsafe_code)]

#[path = "reader_pdf_surface.rs"]
pub(crate) mod surface;
#[path = "reader_raster.rs"]
mod raster;
pub(crate) use raster::PdfJob;
use raster::{Request, Update};
use super::{LoadedReaderDoc, empty_reader_tab};
use crate::reader_services::{lru_put_page_bitmap, restore_pdf_position};
use crate::state::{AppState, DispatchEffects};
use litboard_model::PaperSnapshot;
use litboard_ui::{PageThumbView, ReaderTabView, RightPanelTab};
use std::path::Path;
use std::sync::mpsc::TryRecvError;

impl AppState {
    /// 桌面端先激活空标签，后台读取文件。
    pub(crate) fn begin_pdf_open(
        &mut self, paper: &PaperSnapshot, path: &Path, id: &str, title: &str, fx: &mut DispatchEffects,
    ) -> bool {
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) { return false; }
        let Some(waker) = self.integrations.waker.lock().ok().and_then(|w| w.clone()) else { return false };
        match PdfJob::start(path.to_owned(), waker.clone()) {
            Ok(job) => {
                self.pdf_jobs.insert(id.to_owned(), job);
                let tab = empty_reader_tab(paper, id.to_owned(), title.to_owned(), "PDF", Some(path));
                self.view.reader_tabs.push(tab);
                self.activate_reader(id.to_owned());
                self.view.right_panel = RightPanelTab::AnnotationsNotes;
                waker.wake();
            }
            Err(e) => fx.toast = Some(format!("无法启动 PDF 渲染：{e}")),
        }
        true
    }

    /// 非阻塞接收阅读器后台事件。
    pub fn poll_reader_jobs(&mut self) -> Option<String> {
        self.pdf_jobs.retain(|id, _| self.view.reader_tabs.iter().any(|t| &t.id == id));
        let mut message = None;
        let busy: Vec<_> = self.pdf_jobs.iter().filter(|(_, job)| job.busy).map(|(id, _)| id.clone()).collect();
        for id in busy {
            while let Some(job) = self.pdf_jobs.get_mut(&id).filter(|job| job.busy) {
                match job.results.try_recv() {
                    Ok(Update::Open(doc, bounds)) => {
                        message = self.accept_pdf_open(&id, *doc, bounds).or(message);
                    }
                    Ok(Update::Done) => job.busy = false,
                    Ok(Update::Skipped(page)) => job.failed.push(page),
                    Ok(Update::Error(e)) => {
                        message = Some(e);
                        if !self.open_docs.contains_key(&id) { self.remove_failed_pdf_tab(&id); }
                        else if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) { tab.bitmap_mode = false; }
                    }
                    Ok(update) => self.apply_pdf_update(&id, update),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.disconnect_pdf_worker(&id);
                        message = Some("PDF 渲染线程异常退出".into());
                    }
                }
            }
        }
        self.poll_embedded_scans();
        message.or(self.poll_reader_ocr()).or(self.poll_epub_tts())
    }

    /// 移除失败的占位标签或保留已加载文档。
    fn disconnect_pdf_worker(&mut self, id: &str) {
        if !self.open_docs.contains_key(id) {
            self.remove_failed_pdf_tab(id);
            return;
        }
        self.pdf_jobs.remove(id);
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|tab| tab.id == id) {
            tab.bitmap_mode = false;
        }
    }

    /// 释放未加载的占位标签和任务。
    fn remove_failed_pdf_tab(&mut self, id: &str) {
        self.release_reader_tab(id);
        let tab = litboard_ui::WorkspaceTab::Reader(id.to_owned());
        if self.view.workspace.contains(&tab) {
            self.view.workspace.close(&tab);
            self.sync_workspace_focus();
        }
    }

    /// 加载完成后消费该标签的出处目标。
    fn accept_pdf_open(&mut self, id: &str, doc: LoadedReaderDoc, bounds: Vec<[f64; 4]>) -> Option<String> {
        let job = self.pdf_jobs.get_mut(id)?;
        job.busy = false;
        let pending = job.pending_source.take();
        self.finish_pdf_open(id, doc, bounds);
        pending.and_then(|pos| self.apply_source_position(id, pos, true))
    }

    /// 恢复附件位置，显式跳转优先于上次进度。
    fn finish_pdf_open(&mut self, id: &str, doc: LoadedReaderDoc, bounds: Vec<[f64; 4]>) {
        let Some(pos) = self.view.reader_tabs.iter().position(|t| t.id == id) else { return };
        let saved = self.tab_position(&self.view.reader_tabs[pos]);
        let tab = &mut self.view.reader_tabs[pos];
        let target = tab.pending_scroll_to_page.take();
        tab.page_count = doc.page_count();
        tab.page_bounds_list = bounds;
        tab.outline = doc.outline_titles();
        tab.pdfium_notice = doc.missing_pdfium_notice();
        restore_pdf_position(tab, saved.as_ref(), target);
        if let Some(bounds) = tab.page_bounds_list.get(tab.page_index) { tab.page_bounds = *bounds; }
        let pid = tab.paper_id.clone();
        self.open_docs.insert(id.to_owned(), doc);
        self.sync_pdf_find_options(id);
        self.start_embedded_scan(id);
        if let Some(paper) = self.find_paper_clone(&pid) { self.populate_reader_sidebar_and_epub(&paper, id); }
        self.touch_paper_last_read(&pid);
        if target.is_some() { self.save_tab_position(id); }
    }

    /// 同步滚动位置并请求目标页。
    pub(crate) fn queue_pdf_scroll(&mut self, id: &str, page: usize) -> bool {
        if !self.pdf_jobs.contains_key(id) { return false; }
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) {
            tab.page_index = page.min(tab.page_count.saturating_sub(1));
            tab.page_jump_input = (tab.page_index + 1).to_string();
        }
        self.after_reader_page_changed(id);
        true
    }

    /// 优先渲染当前页，合并视口内缺图请求。
    pub(crate) fn queue_pdf_render(&mut self, id: &str, pages: &[usize], refresh: bool) -> bool {
        let Some(job) = self.pdf_jobs.get_mut(id) else { return false };
        let Some(LoadedReaderDoc::Pdf(pdf, _)) = self.open_docs.get(id) else { return true };
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) else { return true };
        if tab.viewport_w_px == 0 || (!refresh && job.busy) { return true; }
        if refresh { reset_page(tab); job.failed.clear(); }
        let index = tab.page_index;
        let mut missing = Vec::new();
        let count = if tab.spread_two_page { 2 } else { 1 };
        for p in (index..index + count).chain(pages.iter().copied().take(4)) {
            if p < tab.page_count && !tab.page_bitmaps.contains_key(&p) && !missing.contains(&p) && !job.failed.contains(&p) { missing.push(p); }
        }
        if !refresh && missing.is_empty() { return true; }
        let thumbs = self.view.reader_workbench.sidebar_thumbs.get_mut(id)
            .map(|items| needed_thumbs(items, index)).unwrap_or_default();
        let images = missing.iter().map(|&page| (page, surface::sources(tab, page))).collect();
        job.submit(Request {
            root: self.config_dir.clone(), images,
            doc: LoadedReaderDoc::Pdf(pdf.clone(), None), index, zoom: tab.zoom_pct, dpr: tab.render_dpr_x100,
            rotation: tab.rotation_deg, theme: tab.paper_theme, pages: missing, thumbs,
            find: refresh.then(|| tab.find.clone()), scan: !job.scanned,
        });
        if refresh && let Some(waker) = self.integrations.waker.lock().ok().and_then(|w| w.clone()) { waker.wake(); }
        true
    }

    /// 只消费当前通道返回的新页面。
    fn apply_pdf_update(&mut self, id: &str, update: Update) {
        let scanned_update = matches!(&update, Update::Scanned(true));
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) else { return };
        match update {
            Update::Bitmap(page, bmp, data) => {
                lru_put_page_bitmap(&mut tab.page_bitmaps, &mut tab.page_bitmap_lru, page, bmp.clone(), 8);
                surface::prune(tab);
                if let Some(data) = data { tab.pdf_pages.insert(page, std::sync::Arc::new(data)); }
                if page == tab.page_index { tab.page_bitmap = Some(bmp); }
                else if tab.spread_two_page && page == tab.page_index + 1 { tab.second_page_bitmap = Some(bmp); }
            }
            Update::Details(text, bounds, find, hits) => {
                tab.page_text = text;
                tab.page_bounds = bounds;
                if tab.find == find { tab.search_hit_rects = hits; }
            }
            Update::Thumb(page, bmp) => {
                if let Some(item) = self.view.reader_workbench.sidebar_thumbs.get_mut(id).and_then(|v| v.get_mut(page)) {
                    item.bitmap = Some(bmp);
                }
            }
            Update::Scanned(scanned) => {
                tab.is_scanned_no_text = scanned;
                if let Some(job) = self.pdf_jobs.get_mut(id) { job.scanned = true; }
            }
            _ => {}
        }
        if scanned_update { self.suppress_indexed_ocr_banner(id); }
    }
}

/// 缓存命中直接显示，缺图时避免错页。
fn reset_page(tab: &mut ReaderTabView) {
    if tab.page_bitmap_zoom != tab.zoom_pct {
        tab.page_bitmaps.clear();
        tab.page_bitmap_lru.clear();
        tab.page_bitmap_zoom = tab.zoom_pct;
    }
    surface::prune(tab);
    let index = tab.page_index;
    tab.page_bitmap = tab.page_bitmaps.get(&index).cloned();
    tab.second_page_bitmap = tab.spread_two_page.then(|| tab.page_bitmaps.get(&(index + 1)).cloned()).flatten();
    tab.page_bounds = tab.page_bounds_list.get(index).copied().unwrap_or(tab.page_bounds);
    tab.page_ann_overlays = tab.page_ann_overlays_map.get(&index).cloned().unwrap_or_default();
    tab.selection_rects.clear();
    tab.search_hit_rects.clear();
    tab.page_text.clear();
}

/// 回收远页，仅生成当前页附近的缺图。
fn needed_thumbs(items: &mut [PageThumbView], index: usize) -> Vec<usize> {
    let mut missing = Vec::new();
    for item in items {
        let distance = index.abs_diff(item.page_index);
        if distance > 12 { item.bitmap = None; }
        if distance <= 4 && item.bitmap.is_none() { missing.push(item.page_index); }
    }
    missing.sort_by_key(|&p| p.abs_diff(index));
    missing
}
