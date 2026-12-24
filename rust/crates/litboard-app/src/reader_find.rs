//! 阅读标签页的查找选项、全部命中及定位。

use super::LoadedReaderDoc;
use crate::state::AppState;
use litboard_reader_core::{ReaderDocument, SearchOptions};
use litboard_ui::ReaderFindState;

impl LoadedReaderDoc {
    /// 默认选项下的命中摘要。
    pub fn search_hits(&self, query: &str) -> Vec<String> {
        self.find_hits(query, &ReaderFindState::default()).0
    }

    /// 按查找选项返回全部摘要及页码。
    pub fn find_hits(&self, query: &str, find: &ReaderFindState) -> (Vec<String>, Vec<usize>) {
        if query.trim().is_empty() { return Default::default(); }
        let opts = find_options(find);
        let hits = match self { Self::Pdf(d, _) => d.search(query, opts), Self::Epub(d) => d.search(query, opts) }.unwrap_or_default();
        hits.into_iter().map(|h| (format!("P.{} · {}", h.page, h.excerpt), h.page_index)).unzip()
    }

    /// 高亮与命中统计使用相同选项。
    pub(crate) fn find_rects(&self, page: usize, find: &ReaderFindState) -> Vec<[f64; 4]> {
        let Self::Pdf(pdf, _) = self else { return Vec::new() };
        pdf.search_page_rects_with(page, &find.query, find_options(find)).unwrap_or_default()
    }
}

/// 查询所有命中，不限制页数或条数。
fn find_options(find: &ReaderFindState) -> SearchOptions {
    SearchOptions { case_sensitive: find.case_sensitive, whole_word: find.whole_word, limit: usize::MAX }
}

impl AppState {
    /// 更新本标签全部命中及当前页高亮。
    pub(crate) fn reader_search_in_page(&mut self, tab_id: &str, query: &str) {
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == tab_id) else { return };
        let active = self.view.active_tab_id.as_deref() == Some(tab_id);
        let mut find = if active { self.view.reader_workbench.find_state.clone() } else { tab.find.clone() };
        find.query = query.to_owned();
        if active && tab.kind == "PDF" { self.remember_pdf_find_options(find.case_sensitive, find.whole_word); }
        self.update_reader_find(tab_id, find);
        if let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == tab_id)
            && let Some(&page) = tab.search_pages.get(tab.find.active_hit_idx) && page != tab.page_index
        {
            self.reader_jump_page(tab_id, page + 1);
        }
    }

    /// 只改查找结果，保持当前视口。
    fn update_reader_find(&mut self, id: &str, mut find: ReaderFindState) {
        let Some(doc) = self.open_docs.get(id) else { return };
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) else { return };
        tab.search_query.clone_from(&find.query);
        (tab.search_hits, tab.search_pages) = doc.find_hits(&find.query, &find);
        find.total_hits = tab.search_pages.len();
        find.active_hit_idx = tab.search_pages.iter().position(|&p| p == tab.page_index).unwrap_or_default();
        tab.search_hit_rects = doc.find_rects(tab.page_index, &find);
        tab.find = find;
        if self.view.active_tab_id.as_deref() == Some(id) { self.view.reader_workbench.find_state = tab.find.clone(); }
    }

    /// 加载全局查找开关，不恢复查询历史。
    pub(crate) fn sync_pdf_find_options(&mut self, id: &str) {
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == id && t.kind == "PDF") else { return };
        let (case_sensitive, whole_word) = (self.settings.pdf_find_case_sensitive, self.settings.pdf_find_whole_word);
        if (tab.find.case_sensitive, tab.find.whole_word) != (case_sensitive, whole_word) {
            self.update_reader_find(id, ReaderFindState { case_sensitive, whole_word, ..tab.find.clone() });
        } else if self.view.active_tab_id.as_deref() == Some(id) {
            self.view.reader_workbench.find_state = tab.find.clone();
        }
    }

    /// 按实际变化单独保存两个查找开关。
    fn remember_pdf_find_options(&mut self, case: bool, word: bool) {
        if (self.settings.pdf_find_case_sensitive, self.settings.pdf_find_whole_word) == (case, word) { return; }
        let mut updated = self.settings.clone();
        (updated.pdf_find_case_sensitive, updated.pdf_find_whole_word) = (case, word);
        if self.library.is_some()
            && let Err(err) = crate::app_settings::save_settings_atomic(&self.settings_rt.config_dir, &updated)
        {
            self.report_library_error("保存 PDF 查找选项", err);
            return;
        }
        self.settings = updated;
    }

    /// 循环移动游标并滚动到命中页。
    pub(crate) fn step_reader_find(&mut self, tab_id: &str, forward: bool) {
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        if forward { tab.find.step_next(); } else { tab.find.step_prev(); }
        if self.view.active_tab_id.as_deref() == Some(tab_id) {
            self.view.reader_workbench.find_state = tab.find.clone();
        }
        if let Some(&page) = tab.search_pages.get(tab.find.active_hit_idx) {
            self.reader_jump_page(tab_id, page + 1);
        }
    }
}
