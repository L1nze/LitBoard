//! EPUB 书内搜索与批注恢复（对齐 `js/epub.js` 的锚点上下文与 CFI 回退策略）。

use crate::EpubChapter;
use crate::cfi::{ResolvedLocation, compare_cfi, resolve_location};
use litboard_reader_core::ReaderAnnotation;

/// 单条 EPUB 书内搜索命中（可直接转为 `TextAnchor` 与 CFI）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubSearchMatch {
    /// 0 基 spine 章节索引。
    pub spine_index: usize,
    /// 章内字符偏移。
    pub offset: usize,
    /// 命中的原文精确文本。
    pub exact: String,
    /// 前文 32 字符上下文。
    pub prefix: String,
    /// 后文 32 字符上下文。
    pub suffix: String,
    /// 前后各 24 字符的展示摘要。
    pub excerpt: String,
}

/// 恢复定位后的 EPUB 批注项。
#[derive(Debug, Clone, PartialEq)]
pub struct RestoredEpubAnnotation {
    /// 原始批注记录。
    pub annotation: ReaderAnnotation,
    /// 实际解析出的章节与定位来源。
    pub location: ResolvedLocation,
}

/// 在章节纯文本数组中查找全部匹配项并生成上下文锚点。
pub fn search_chapters(
    chapters: &[String],
    query: &str,
    case_sensitive: bool,
    limit: usize,
) -> Vec<EpubSearchMatch> {
    let q = query.trim();
    if q.is_empty() || limit == 0 {
        return Vec::new();
    }
    let needle: Vec<char> = if case_sensitive {
        q.chars().collect()
    } else {
        q.to_lowercase().chars().collect()
    };
    let mut hits = Vec::new();
    for (spine_index, raw) in chapters.iter().enumerate() {
        if hits.len() >= limit || raw.is_empty() {
            continue;
        }
        search_single_chapter(spine_index, raw, &needle, case_sensitive, limit, &mut hits);
    }
    hits
}

/// 在单个章节纯文本中扫描匹配项并收集上下文。
fn search_single_chapter(
    spine_index: usize,
    raw: &str,
    needle: &[char],
    case_sensitive: bool,
    limit: usize,
    hits: &mut Vec<EpubSearchMatch>,
) {
    let raw_chars: Vec<char> = raw.chars().collect();
    let hay: Vec<char> = raw_chars
        .iter()
        .map(|&c| {
            if case_sensitive {
                c
            } else {
                let mut lc = c.to_lowercase();
                match (lc.next(), lc.next()) {
                    (Some(single), None) => single,
                    _ => c,
                }
            }
        })
        .collect();
    let nlen = needle.len();
    let mut pos = 0usize;
    while pos + nlen <= hay.len() && hits.len() < limit {
        if &hay[pos..pos + nlen] == needle {
            hits.push(build_match(spine_index, &raw_chars, pos, nlen));
            pos += nlen.max(1);
        } else {
            pos += 1;
        }
    }
}

/// 根据命中的字符起止位置截取精确文本、前后缀与摘要。
fn build_match(spine_index: usize, chars: &[char], idx: usize, len: usize) -> EpubSearchMatch {
    let end = idx + len;
    let exact: String = chars[idx..end].iter().collect();
    let prefix: String = chars[idx.saturating_sub(32)..idx].iter().collect();
    let suffix: String = chars[end..(end + 32).min(chars.len())].iter().collect();
    let raw_excerpt: String = chars[idx.saturating_sub(24)..(end + 24).min(chars.len())]
        .iter()
        .collect();
    let excerpt = raw_excerpt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    EpubSearchMatch {
        spine_index,
        offset: idx,
        exact,
        prefix,
        suffix,
        excerpt,
    }
}

/// 按 CFI 顺序恢复全部 EPUB 批注定位（旧 CFI 失败自动回退 textAnchor 再回退章节）。
pub fn restore_annotations(
    chapters: &[EpubChapter],
    annotations: &[ReaderAnnotation],
) -> Vec<RestoredEpubAnnotation> {
    let mut sorted = annotations.to_vec();
    sorted.sort_by(|a, b| {
        compare_cfi(
            a.position.cfi.as_deref().unwrap_or(""),
            b.position.cfi.as_deref().unwrap_or(""),
        )
    });
    sorted
        .into_iter()
        .map(|ann| {
            let loc = resolve_location(
                chapters,
                ann.position.cfi.as_deref(),
                ann.position.text_anchor.as_ref(),
                ann.position.page_index,
            );
            RestoredEpubAnnotation {
                annotation: ann,
                location: loc,
            }
        })
        .collect()
}
