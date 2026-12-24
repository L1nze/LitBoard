//! 阅读器整篇批注汇总、纯 Rust OOXML `.docx` 导出、LRU 连续页渲染与两段式缩放定稿。

use crate::actions_library::now_millis;
use crate::reader_services::{
    lru_put_page_bitmap, render_doc_styled_bitmap_dpr,
};
use crate::settings_ops_extra::open_path_with_system;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::reader_render::surface;
use crate::tools_bridge::LoadedReaderDoc;
use litboard_model::{AnnotationSnapshot, NoteSnapshot, PaperSnapshot};
use litboard_types::PaperId;
use crate::live_docx::write_docx;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "reader_docx.rs"]
mod docx;
#[path = "reader_pdf_export.rs"]
mod pdf_export;
pub(crate) use pdf_export::PdfExport;

/// 可注入的外部文件打开回调类型（供无头测试拦截系统拉起）。
pub type ExternalOpenHook = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

impl AppState {
    /// 注入外部打开文件钩子（供无头测试捕获路径而不弹出系统阅读器）。
    pub fn set_external_open_hook(&mut self, hook: ExternalOpenHook) { self.external_open_hook = Some(hook); }

    /// 只恢复实际激活的附件。
    pub(crate) fn on_reader_opened(&mut self, pid: &PaperId) {
        let Some(tab_id) = self.view.active_tab_id.clone().filter(|id| self.view.reader_tabs.iter().any(|t| &t.paper_id == pid && &t.id == id)) else { return };
        if self.library.is_some() || self.pdf_jobs.contains_key(&tab_id) || self.view.reader_workbench.epub_views.contains_key(&tab_id) { return; }
        self.restore_readpos_and_touch_recent(&tab_id);
    }

    /// 按附件恢复页码、缩放或章节。
    pub(crate) fn restore_readpos_and_touch_recent(&mut self, tab_id: &str) {
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == tab_id) else { return };
        let (paper_id, epub) = (tab.paper_id.clone(), tab.kind == "EPUB");
        let saved = (tab.page_index == 0 && !tab.fit_width_applied).then(|| self.tab_position(tab)).flatten();
        self.touch_paper_last_read(&paper_id);
        if epub {
            if let Some(saved) = saved {
                self.restore_epub_prefs(tab_id, &saved);
                let anchor = saved.text_anchor.as_ref().map(crate::epub_ops::navigation::text_anchor);
                self.locate_epub_anchor(tab_id, saved.page, &saved.cfi, anchor.as_ref(), false);
            }
            return;
        }
        self.sync_pdf_find_options(tab_id);
        if let Some(saved) = saved {
            if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                crate::reader_services::restore_pdf_position(tab, Some(&saved), tab.pending_scroll_to_page);
            }
            self.refresh_reader_tab_visuals(tab_id);
        } else {
            self.refresh_reader_thumbs(tab_id);
            if let Some(doc) = self.open_docs.get(tab_id)
                && let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
                surface::sync_pages(tab, doc, self.config_dir.as_deref());
            }
        }
    }

    /// 翻页或缩放后刷新并记录附件位置。
    pub(crate) fn after_reader_page_changed(&mut self, tab_id: &str) { self.refresh_reader_tab_visuals(tab_id); self.persist_reader_position(tab_id); }

    /// 刷新当前附件的位图与查找高亮。
    pub(crate) fn refresh_reader_tab_visuals(&mut self, tab_id: &str) {
        if self.queue_pdf_render(tab_id, &[], true) { return; }
        self.refresh_reader_thumbs(tab_id);
        let Some((idx, zoom, dpr, rot, theme, spread, find)) = self.view.reader_tabs.iter().find(|t| t.id == tab_id)
            .map(|t| (t.page_index, t.zoom_pct, t.render_dpr_x100, t.rotation_deg, t.paper_theme, t.spread_two_page, t.find.clone()))
        else { return };
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let (bounds, text, hits) = (doc.page_bounds(idx), doc.page_text(idx), doc.find_rects(idx, &find));
        let bmp1 = render_doc_styled_bitmap_dpr(doc, idx, zoom, dpr, rot, theme);
        let bmp2 = (spread && idx + 1 < doc.page_count()).then(|| render_doc_styled_bitmap_dpr(doc, idx + 1, zoom, dpr, rot, theme)).flatten();
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            if t.page_bitmap_zoom != zoom { t.page_bitmaps.clear(); t.page_bitmap_lru.clear(); t.page_bitmap_zoom = zoom; }
            if let Some(ref b) = bmp1 { lru_put_page_bitmap(&mut t.page_bitmaps, &mut t.page_bitmap_lru, idx, b.clone(), 8); }
            if let Some(ref b2) = bmp2 { lru_put_page_bitmap(&mut t.page_bitmaps, &mut t.page_bitmap_lru, idx + 1, b2.clone(), 8); }
            (t.page_bounds, t.page_text, t.page_bitmap, t.second_page_bitmap) = (bounds, text, bmp1, bmp2);
            t.search_hit_rects = hits;
            t.page_ann_overlays = t.page_ann_overlays_map.get(&idx).cloned().unwrap_or_default();
            t.selection_rects.clear();
            surface::sync_pages(t, doc, self.config_dir.as_deref());
        }
    }

    /// 连续滚动时同步本页高亮和进度。
    pub(crate) fn reader_sync_current_page(&mut self, tab_id: &str, page_index: usize) {
        if self.queue_pdf_scroll(tab_id, page_index) { return; }
        let Some(t) = self.view.reader_tabs.iter().find(|t| t.id == tab_id) else { return };
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let idx = page_index.min(doc.page_count().saturating_sub(1));
        let (bounds, text, hits) = (doc.page_bounds(idx), doc.page_text(idx), doc.find_rects(idx, &t.find));
        let overlays = t.page_ann_overlays_map.get(&idx).cloned().unwrap_or_default();
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            (t.page_index, t.page_jump_input, t.page_bounds, t.page_text) = (idx, (idx + 1).to_string(), bounds, text);
            (t.search_hit_rects, t.page_ann_overlays) = (hits, overlays);
            if let Some(b) = t.page_bitmaps.get(&idx).cloned() { t.page_bitmap = Some(b); }
            t.second_page_bitmap = t.spread_two_page.then(|| t.page_bitmaps.get(&(idx + 1)).cloned()).flatten();
        }
        self.refresh_reader_thumbs(tab_id);
        self.persist_reader_position(tab_id);
    }

    /// 连续滚动按需光栅化视口附近未缓存页并维护最多 8 页的 LRU 位图缓存。
    pub(crate) fn reader_ensure_pages_rendered(&mut self, tab_id: &str, pages: &[usize]) {
        self.rasterize_pages_into_lru(tab_id, pages, 4, false);
    }

    /// 两段式缩放阶段 2 定稿：淘汰旧缩放缓存，仅按 1:1 HiDPI 重绘当前可见 1–2 页。
    pub(crate) fn reader_settle_zoom(&mut self, tab_id: &str, pages: &[usize]) {
        self.rasterize_pages_into_lru(tab_id, pages, 3, true);
        self.persist_reader_position(tab_id);
    }

    /// 按需缓存可见页，缩放定稿淘汰旧帧。
    fn rasterize_pages_into_lru(&mut self, tab_id: &str, pages: &[usize], limit: usize, clear_first: bool) {
        if self.queue_pdf_render(tab_id, pages, clear_first) { return; }
        let Some((zoom, dpr, rot, theme, cur_idx, spread)) = self.view.reader_tabs.iter().find(|t| t.id == tab_id)
            .map(|t| (t.zoom_pct, t.render_dpr_x100, t.rotation_deg, t.paper_theme, t.page_index, t.spread_two_page))
        else { return };
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let list: Vec<usize> = if pages.is_empty() { vec![cur_idx] } else { pages.iter().copied().take(limit).collect() };
        let rendered: Vec<_> = list.into_iter().filter(|&p| p < doc.page_count())
            .filter_map(|p| render_doc_styled_bitmap_dpr(doc, p, zoom, dpr, rot, theme).map(|b| (p, b))).collect();
        if let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            if clear_first { t.page_bitmaps.clear(); t.page_bitmap_lru.clear(); t.zoom_dirty_at = None; }
            t.page_bitmap_zoom = zoom;
            for (p, b) in rendered { lru_put_page_bitmap(&mut t.page_bitmaps, &mut t.page_bitmap_lru, p, b, 8); }
            surface::sync_pages(t, doc, self.config_dir.as_deref());
            if let Some(b) = t.page_bitmaps.get(&cur_idx).cloned() { t.page_bitmap = Some(b); }
            t.second_page_bitmap = spread.then(|| t.page_bitmaps.get(&(cur_idx + 1)).cloned()).flatten();
        }
    }

    /// 记录当前附件位置及最近阅读时间。
    pub(crate) fn persist_reader_position(&mut self, tab_id: &str) {
        let Some(pid) = self.view.reader_tabs.iter().find(|t| t.id == tab_id).map(|t| t.paper_id.clone()) else { return };
        self.save_tab_position(tab_id);
        self.touch_paper_last_read(&pid);
    }

    /// 每分钟最多保存一次最近阅读时间。
    pub(crate) fn touch_paper_last_read(&mut self, pid: &PaperId) {
        let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid) else { return };
        let now = now_millis();
        if paper.last_read_at.is_some_and(|prev| now.saturating_sub(prev) < 60_000) { return; }
        if let Some(svc) = &mut self.library {
            match svc.record_read_at(pid.as_str(), now) {
                Ok(true) => self.rebuild_projection(),
                Ok(false) => {},
                Err(err) => { self.report_library_error("记录阅读时间", err); }
            }
        } else if let Some(paper) = self.memory_ws.papers.iter_mut().find(|p| &p.id == pid) {
            paper.last_read_at = Some(now);
            self.rebuild_projection();
        }
    }

    /// 使用系统默认外部程序打开当前标签页对应的本地 PDF/EPUB 文件。
    pub(crate) fn reader_open_external(&mut self, tab_id: &str, fx: &mut DispatchEffects) {
        let Some(disk_path) = self.resolve_reader_disk_path(tab_id) else {
            fx.toast = Some("当前文档为内存预览副本，暂无本地磁盘文件可外部打开".into()); return;
        };
        let res = match &self.external_open_hook { Some(hook) => hook(&disk_path), None => open_path_with_system(&disk_path) };
        fx.toast = Some(match res { Ok(()) => format!("已通过外部程序打开：{}", disk_path.display()), Err(err) => err });
    }

    /// 只解析当前标签对应的本地文件。
    fn resolve_reader_disk_path(&self, tab_id: &str) -> Option<PathBuf> {
        match self.open_docs.get(tab_id)? {
            LoadedReaderDoc::Pdf(_, Some(p)) if p.is_file() => Some(p.clone()),
            LoadedReaderDoc::Pdf(_, _) => None,
            LoadedReaderDoc::Epub(_) => {
                let t = self.view.reader_tabs.iter().find(|t| t.id == tab_id)?;
                self.workspace_ref().papers.iter().find(|p| p.id == t.paper_id)?.attachments.iter()
                    .find(|a| a.id.as_str() == t.attachment_id).map(|a| PathBuf::from(&a.path)).filter(|p| p.is_file())
            }
        }
    }

    /// 按附件新建汇总，保留已有同名笔记。
    pub(crate) fn reader_all_annotations_to_note(&mut self, tab_id: &str, fx: &mut DispatchEffects) {
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == tab_id) else { return };
        let Some(paper) = self.scoped_paper(tab) else { return };
        let count = paper.pdf_annotations.len();
        if count == 0 { fx.toast = Some("当前附件暂无批注可汇总".into()); return; }
        let title = if paper.attachments.len() > 1 {
            format!("批注汇总 · {} · {}", paper.title, tab.title)
        } else { format!("批注汇总 · {}", paper.title) };
        let content = format_annotations_markdown(&paper);
        if self.append_reader_block(&paper.id, None, content, title.clone(), true, fx) {
            fx.toast = Some(format!("已汇总 {count} 条批注至笔记「{title}」"));
        }
    }

    /// 按原保存框目标导出笔记或批注。
    pub(crate) fn reader_export_note_docx(&mut self, tab_id: &str, path: &str, fx: &mut DispatchEffects) {
        let epub = self.view.reader_tabs.iter().find(|tab| tab.id == tab_id && tab.kind == "EPUB");
        let result = if let Some(tab) = epub {
            let pid = tab.paper_id.clone();
            let note_id = self.view.reader_workbench.epub_views.get_mut(tab_id).and_then(|v| v.pending_note_export.take());
            self.export_selected_epub_note(&pid, note_id.as_deref(), Path::new(path))
        } else { self.export_pdf_word(tab_id, Path::new(path)) };
        fx.toast = Some(match result {
            Ok(()) => format!("已导出所选笔记或批注：{path}"),
            Err(err) if Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")) => {
                format!("导出 Markdown 失败：{err}")
            }
            Err(err) => format!("导出 Word 失败：{err}"),
        });
    }

    /// 仅导出打开保存框时选择的笔记。
    fn export_selected_epub_note(&self, pid: &PaperId, note_id: Option<&str>, path: &Path) -> Result<(), String> {
        let mut paper = self.find_paper_clone(pid).filter(|p| p.deleted_at.is_none()).ok_or("找不到笔记所属文献")?;
        self.export_selected_note(&mut paper, note_id.ok_or("未选择笔记")?, None, path)
    }
}

/// 按页汇总可追踪的批注摘录。
pub fn format_annotations_markdown(paper: &PaperSnapshot) -> String {
    let mut anns: Vec<&AnnotationSnapshot> = crate::reader_services::resolved_annotations(paper).collect();
    anns.sort_by_key(|a| (a.position.page_index.unwrap_or(0), a.created_at));
    let mut out = format!("# 批注汇总 · {}\n\n", paper.title);
    for ann in anns {
        let page = ann.position.page_index.map(|i| format!("P.{}", i + 1)).unwrap_or_else(|| "EPUB".into());
        out.push_str(&format!("*({page} · {})*\n\n", ann.kind));
        out.push_str(&crate::reader_workbench_ops::annotation_block(paper, ann));
        out.push_str("\n\n");
    }
    out
}

/// 导出笔记的 Markdown 正文与内部回链。
pub fn export_note_markdown(note: &NoteSnapshot, papers: &[&PaperSnapshot]) -> String {
    crate::rich_note::markdown(note, papers).into_owned()
}

/// 构建单篇文献阅读笔记与批注汇总的纯 Rust OOXML `.docx` 字节流。
pub fn build_reading_note_docx_bytes(paper: &PaperSnapshot, notes: &[&NoteSnapshot]) -> Result<Vec<u8>, String> {
    docx::build(paper, notes, &[paper], &litboard_citation::preset_csl_style("apa"), None)
}

/// 将单篇文献的阅读笔记与批注导出为 `.docx` 文件并返回导出项数。
pub fn write_reading_note_docx(path: &Path, paper: &PaperSnapshot, notes: &[&NoteSnapshot]) -> Result<usize, String> {
    let bytes = build_reading_note_docx_bytes(paper, notes)?;
    write_docx(path, &bytes)?;
    Ok(notes.len() + crate::reader_services::resolved_annotations(paper).count())
}

/// 组装作者、年份、期刊与 DOI 引文头文本。
fn format_citation_header(paper: &PaperSnapshot) -> String {
    let authors = if paper.authors.is_empty() { "佚名".to_owned() } else { paper.authors.join(", ") };
    let mut parts = vec![authors, paper.year.map_or_else(|| "n.d.".into(), |y| y.to_string())];
    if !paper.venue.trim().is_empty() { parts.push(paper.venue.trim().to_owned()); }
    if !paper.doi.trim().is_empty() { parts.push(format!("DOI: {}", paper.doi.trim())); }
    parts.join(" · ")
}
