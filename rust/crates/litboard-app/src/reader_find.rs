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
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let Some(t) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        let find = &mut self.view.reader_workbench.find_state;
        find.query = query.to_owned();
        t.search_query = find.query.clone();
        (t.search_hits, t.search_pages) = doc.find_hits(query, find);
        find.total_hits = t.search_pages.len();
        find.active_hit_idx = t.search_pages.iter().position(|&p| p == t.page_index).unwrap_or_default();
        t.find = find.clone();
        t.search_hit_rects = doc.find_rects(t.page_index, find);
        if let Some(&page) = t.search_pages.get(find.active_hit_idx) && page != t.page_index {
            self.reader_jump_page(tab_id, page + 1);
        }
    }

    /// 循环移动游标并滚动到命中页。
    pub(crate) fn step_reader_find(&mut self, tab_id: &str, forward: bool) {
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        if forward { tab.find.step_next(); } else { tab.find.step_prev(); }
        self.view.reader_workbench.find_state = tab.find.clone();
        if let Some(&page) = tab.search_pages.get(tab.find.active_hit_idx) {
            self.reader_jump_page(tab_id, page + 1);
        }
    }
}
