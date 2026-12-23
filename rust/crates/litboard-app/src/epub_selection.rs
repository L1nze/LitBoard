//! 将富文本块字符位置映射至电子书文本节点。
#![forbid(unsafe_code)]
use litboard_reader_epub::{EpubChapter, EpubDocument};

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
