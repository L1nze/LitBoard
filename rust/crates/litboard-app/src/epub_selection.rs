//! 将富文本块字符位置映射至电子书文本节点。
#![forbid(unsafe_code)]
use super::{epub_load_chapter, navigation, split_chapter_paragraphs};
use litboard_model::PaperSnapshot;
use litboard_reader_epub::{EpubChapter, EpubDocument, EpubSearchMatch, build_chapter_cfi, search_chapters};
use litboard_ui::epub_reader::{EpubReaderViewState, EpubSearchHitView};

/// 按显示顺序匹配原文，跳过合并的空白。
pub(super) fn offsets(ch: &EpubChapter, paragraphs: &[String], idx: usize, lo: usize, hi: usize) -> Option<(usize,usize)> {
    let mut source = ch.text_nodes.iter().flat_map(|n| n.data.chars()).enumerate().peekable();
    let mut start = None;
    for (i, paragraph) in paragraphs.iter().take(idx + 1).enumerate() {
        for (j, c) in paragraph.chars().enumerate() {
            let (pos, next) = *source.peek()?;
            if i == idx && j == lo && c.is_whitespace() { start = Some(pos); }
            let mut end = pos;
            if c.is_whitespace() {
                while let Some((p, _)) = source.next_if(|(_, ch)| ch.is_whitespace()) { end = p + 1; }
            } else {
                let (p, _) = if next == c { source.next()? } else { source.find(|(_, v)| *v == c)? };
                if i == idx && j == lo { start = Some(p); }
                end = p + 1;
            }
            if i == idx && j + 1 == hi { return Some((start?, end)); }
        }
    }
    None
}

/// 从选区本身读取上下文，区分重复的句子。
pub(super) fn context(doc: Option<&EpubDocument>, idx: usize, cfi: &str, exact: &str) -> (String, String) {
    let Some(ch) = doc.and_then(|d| d.chapters().get(idx)) else { return Default::default() };
    let text: String = ch.text_nodes.iter().map(|n| n.data.as_str()).collect();
    let start = cfi.split_once("!/4/2/1:").and_then(|(_, s)| s.split_once(','))
        .and_then(|(n, _)| n.parse::<usize>().ok()).and_then(|n| text.char_indices().nth(n))
        .map(|(p, _)| p).filter(|p| text[*p..].starts_with(exact)).or_else(|| text.find(exact));
    let Some(at) = start else { return Default::default() };
    let prefix = text[..at].chars().rev().take(32).collect::<Vec<_>>().into_iter().rev().collect();
    let suffix = text[at + exact.len()..].chars().take(32).collect();
    (prefix, suffix)
}

/// 查找全书并选中首个命中。
pub fn epub_search_book(doc: &EpubDocument, view: &mut EpubReaderViewState, query: &str) {
    epub_search_from_chapter(doc, view, query, None);
}

/// 从指定全文命中章节开始定位。
pub(super) fn epub_search_from_chapter(doc: &EpubDocument, view: &mut EpubReaderViewState, query: &str, preferred: Option<usize>) {
    view.search_query = query.to_owned();
    let chapters = doc.chapter_plain_texts();
    let mut hits = search_chapters(&chapters, query, false, 64);
    if let Some(idx) = preferred.filter(|i| !hits.iter().any(|hit| hit.spine_index == *i))
        && let Some(text) = chapters.get(idx)
        && let Some(mut hit) = search_chapters(std::slice::from_ref(text), query, false, 1).pop() {
        if hits.len() == 64 { hits.pop(); }
        hit.spine_index = idx;
        hits.push(hit);
        hits.sort_by_key(|hit| (hit.spine_index, hit.offset));
    }
    view.search_matches = hits.into_iter().filter_map(|hit| map_match(doc, hit)).collect();
    view.match_index = preferred.and_then(|idx| view.search_matches.iter().position(|hit| hit.chapter_index == idx)).unwrap_or(0);
    view.search_match_para = None;
    if preferred.is_none() || view.search_matches.get(view.match_index).is_some_and(|hit| Some(hit.chapter_index) == preferred) {
        focus_match(doc, view);
    }
}

/// 将查找命中映射至原始文本节点。
fn map_match(doc: &EpubDocument, hit: EpubSearchMatch) -> Option<EpubSearchHitView> {
    let ch = doc.chapters().get(hit.spine_index)?;
    let (start, end) = offsets(ch, std::slice::from_ref(&ch.plain_text), 0, hit.offset, hit.offset + hit.exact.chars().count())?;
    Some(EpubSearchHitView { chapter_index: hit.spine_index, char_offset: start, excerpt: hit.excerpt,
        cfi: build_chapter_cfi(ch.spine_index, &ch.id, start, end) })
}

/// 循环切换全书查找命中。
pub fn epub_step_match(doc: &EpubDocument, view: &mut EpubReaderViewState, delta: isize) {
    if view.search_matches.is_empty() { return; }
    view.match_index = ((view.match_index as isize + delta).rem_euclid(view.search_matches.len() as isize)) as usize;
    focus_match(doc, view);
}

/// 把 EPUB 视图移到当前命中位置。
fn focus_match(doc: &EpubDocument, view: &mut EpubReaderViewState) {
    let Some(hit) = view.search_matches.get(view.match_index).cloned() else { return; };
    epub_load_chapter(doc, view, hit.chapter_index);
    view.selected_cfi.clone_from(&hit.cfi);
    if let Some(ch) = doc.chapters().get(hit.chapter_index) {
        view.search_match_para = paragraph_at_offset(ch, &view.chapter_paragraphs, hit.char_offset);
        navigation::set_target(view, view.search_match_para.unwrap_or(0), hit.cfi);
    }
}

/// 建立富文本块对应的可检索正文段。
pub(super) fn chapter_paragraphs(ch: &EpubChapter) -> Vec<String> {
    if ch.blocks.is_empty() { return split_chapter_paragraphs(&ch.plain_text); }
    ch.blocks.iter().map(|b| b.text().split_whitespace().collect::<Vec<_>>().join(" ")).collect()
}

/// 从连续节点字符偏移找出显示段落。
pub(crate) fn paragraph_at_offset(ch: &EpubChapter, paragraphs: &[String], offset: usize) -> Option<usize> {
    let mut source = ch.text_nodes.iter().flat_map(|n| n.data.chars()).enumerate().peekable();
    let mut last = None;
    for (idx, para) in paragraphs.iter().enumerate().filter(|(_, para)| !para.is_empty()) {
        for c in para.chars() {
            if c.is_whitespace() {
                while source.next_if(|(_, ch)| ch.is_whitespace()).is_some() {}
            } else if let Some((pos, _)) = source.find(|(_, candidate)| *candidate == c) {
                if pos >= offset { return Some(idx); }
            } else { return last; }
        }
        last = Some(idx);
    }
    last
}

/// 按 CFI 定位到实际章节与段落，重复文本不会跨章误标记。
pub(crate) fn refresh_annotation_paragraphs(doc: &EpubDocument, paper: &PaperSnapshot, att: &str, view: &mut EpubReaderViewState) {
    view.annotation_paragraphs = annotation_paragraphs(doc, paper, att);
}

/// 找出包含批注的段落。
pub(crate) fn annotation_paragraphs(doc: &EpubDocument, paper: &PaperSnapshot, att: &str) -> std::collections::BTreeMap<usize, Vec<usize>> {
    let mut marks_by_chapter = std::collections::BTreeMap::<usize, Vec<usize>>::new();
    for ann in crate::reader_services::attachment_annotations(paper, att) {
        let anchor = ann.position.text_anchor.as_ref().map(navigation::text_anchor);
        let location = doc.resolve_location(ann.position.cfi.as_deref(), anchor.as_ref(), None);
        let Some((ch, range)) = doc.chapters().get(location.chapter_index).zip(location.range) else { continue; };
        let raw = ch.text_nodes.iter().take(range.start_node).map(|n| n.data.chars().count()).sum::<usize>() + range.start_offset;
        let paragraphs = chapter_paragraphs(ch);
        if let Some(idx) = paragraph_at_offset(ch, &paragraphs, raw) {
            let marks = marks_by_chapter.entry(location.chapter_index).or_default();
            if !marks.contains(&idx) { marks.push(idx); }
        }
    }
    marks_by_chapter
}
