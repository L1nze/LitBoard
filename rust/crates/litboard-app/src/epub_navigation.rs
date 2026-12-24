//! 电子书段落导航、位置回退与视口同步。

use super::{epub_load_chapter, selection};
use crate::{state::AppState, tools_bridge::LoadedReaderDoc};
use litboard_protocol::TextAnchorSnapshot;
use litboard_reader_core::TextAnchor;
use litboard_reader_epub::{EpubChapter, EpubDocument, ResolutionSource, build_chapter_cfi};
use litboard_ui::epub_reader::EpubReaderViewState;

/// 转换已持久化的文本锚。
pub(crate) fn text_anchor(anchor: &TextAnchorSnapshot) -> TextAnchor {
    TextAnchor { exact: anchor.exact.clone(), prefix: anchor.prefix.clone(), suffix: anchor.suffix.clone(), offset: None }
}

/// 将定位结果映射到正文段落。
pub(crate) fn navigate(
    doc: &EpubDocument, view: &mut EpubReaderViewState, page: usize, cfi: &str,
    anchor: Option<&TextAnchor>, require_location: bool,
) -> bool {
    let loc = doc.resolve_location(Some(cfi), anchor, Some(page));
    if require_location && loc.source == ResolutionSource::ChapterFallback { return false; }
    epub_load_chapter(doc, view, loc.chapter_index);
    if let Some((ch, range)) = doc.chapters().get(loc.chapter_index).zip(loc.range) {
        let raw = ch.text_nodes[..range.start_node].iter().map(|n| n.data.chars().count()).sum::<usize>() + range.start_offset;
        let para = selection::paragraph_at_offset(ch, &view.chapter_paragraphs, raw).unwrap_or(0);
        view.selected_cfi = if loc.source == ResolutionSource::Cfi { cfi.to_owned() }
            else { build_chapter_cfi(ch.spine_index, &ch.id, raw, raw) };
        set_target(view, para, view.selected_cfi.clone());
    } else if loc.source == ResolutionSource::Cfi {
        view.selected_cfi = cfi.to_owned();
        view.reading_cfi = cfi.to_owned();
    }
    true
}

/// 设定滚动前先保留目标锚。
pub(super) fn set_target(view: &mut EpubReaderViewState, para: usize, cfi: String) {
    view.pending_scroll_para = Some(para);
    view.visible_para = para;
    view.reading_cfi = cfi;
}

/// 从当前可见段生成可迁移文本锚。
pub(crate) fn reading_anchor(view: &EpubReaderViewState, chapter: &EpubChapter) -> Option<TextAnchorSnapshot> {
    let para = view.chapter_paragraphs.get(view.visible_para)?;
    if para.trim().is_empty() { return None; }
    let len = para.chars().count().min(128);
    let (start, end) = selection::offsets(chapter, &view.chapter_paragraphs, view.visible_para, 0, len)?;
    let text: String = chapter.text_nodes.iter().map(|n| n.data.as_str()).collect();
    let prefix = text.chars().take(start).skip(start.saturating_sub(24)).collect();
    let exact: String = text.chars().skip(start).take(end - start).collect();
    let suffix = text.chars().skip(end).take(24).collect();
    Some(TextAnchorSnapshot { exact, prefix, suffix })
}

/// 更新章节视口锚点与选区分离。
pub(super) fn update_visible(doc: &EpubDocument, view: &mut EpubReaderViewState, chapter_index: usize, para: usize) -> bool {
    if view.chapter_index != chapter_index || view.visible_para == para { return false; }
    let Some(chapter) = doc.chapters().get(chapter_index) else { return false };
    let Some((start, _)) = selection::offsets(chapter, &view.chapter_paragraphs, para, 0, 1) else { return false };
    view.visible_para = para;
    view.reading_cfi = build_chapter_cfi(chapter.spine_index, &chapter.id, start, start);
    true
}

impl AppState {
    /// 只记录活动章节的真实可见段落。
    pub(crate) fn sync_epub_visible(&mut self, tab_id: &str, chapter_index: usize, para: usize) {
        if self.view.active_tab_id.as_deref() != Some(tab_id) { return; }
        let Some(LoadedReaderDoc::Epub(doc)) = self.open_docs.get(tab_id) else { return };
        let Some(view) = self.view.reader_workbench.epub_views.get_mut(tab_id) else { return };
        if update_visible(doc, view, chapter_index, para) { self.save_tab_position(tab_id); }
    }

    /// 按命中章节执行并定位全书检索。
    pub(crate) fn open_epub_fulltext_hit(&mut self, tab_id: &str, page: usize, query: &str) {
        let Some(LoadedReaderDoc::Epub(doc)) = self.open_docs.get(tab_id) else { return };
        let Some(view) = self.view.reader_workbench.epub_views.get_mut(tab_id) else { return };
        epub_load_chapter(doc, view, page);
        selection::epub_search_from_chapter(doc, view, query, Some(page));
        self.sync_epub_position(tab_id);
        self.persist_reader_position(tab_id);
    }
}
