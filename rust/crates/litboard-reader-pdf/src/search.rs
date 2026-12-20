//! PDF 文档内搜索纯逻辑：严格对齐文本层下标、空串占位、断词合并与全字边界规则。

use litboard_reader_core::{SearchFragment, SearchOptions, TextItem};
use std::collections::BTreeMap;

/// 折叠字符到原始文本项与字符偏移的反向映射。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CharOrigin {
    item_index: usize,
    char_offset: usize,
}

/// 单页搜索索引（大小写无关与精确版本等长，共享 origins 映射）。
#[derive(Debug, Clone)]
pub struct PageSearchIndex {
    items: Vec<TextItem>,
    haystack: Vec<char>,
    haystack_exact: Vec<char>,
    origins: Vec<Option<CharOrigin>>,
}

/// 单页内单条搜索命中。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSearchMatch {
    /// 与 `TextGeometry.items` 对齐的命中片段组。
    pub fragments: Vec<SearchFragment>,
    /// 命中的原文文本。
    pub text: String,
}

/// 折叠搜索查询文本（空白折叠、去组合音标、全角转半角与可选大小写保留）。
pub fn fold_search_text(text: &str, preserve_case: bool) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            continue;
        }
        for c in fold_char(ch, preserve_case) {
            out.push(c);
        }
    }
    out.trim().to_owned()
}

/// 构建单页折叠搜索索引，保留所有空串占位项以维持 `item_index` 对齐。
pub fn build_page_search_index(items: &[TextItem]) -> PageSearchIndex {
    let mut lower = Vec::new();
    let mut exact = Vec::new();
    let mut origins = Vec::new();

    for (item_idx, item) in items.iter().enumerate() {
        for (char_off, ch) in item.text.chars().enumerate() {
            if ch.is_whitespace() {
                if lower.last().copied() == Some(' ') {
                    continue;
                }
                lower.push(' ');
                exact.push(' ');
                origins.push(Some(CharOrigin {
                    item_index: item_idx,
                    char_offset: char_off,
                }));
                continue;
            }
            push_folded_char(ch, item_idx, char_off, &mut lower, &mut exact, &mut origins);
        }
        apply_line_boundary(items, item_idx, &mut lower, &mut exact, &mut origins);
    }
    PageSearchIndex {
        items: items.to_vec(),
        haystack: lower,
        haystack_exact: exact,
        origins,
    }
}

/// 在已构建的页索引上执行搜索并映射回 `SearchFragment`。
pub fn run_page_search(
    index: &PageSearchIndex,
    query: &str,
    options: SearchOptions,
) -> Vec<PageSearchMatch> {
    let needle: Vec<char> = fold_search_text(query, options.case_sensitive)
        .chars()
        .collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let hay = if options.case_sensitive {
        &index.haystack_exact
    } else {
        &index.haystack
    };
    let mut matches = Vec::new();
    let mut pos = 0usize;
    while pos + needle.len() <= hay.len() {
        let Some(rel) = find_slice(&hay[pos..], &needle) else {
            break;
        };
        let offset = pos + rel;
        if options.whole_word && !is_whole_word(hay, offset, needle.len()) {
            pos = offset + 1;
            continue;
        }
        if let Some(m) = materialize_match(index, offset, offset + needle.len()) {
            matches.push(m);
        }
        pos = offset + needle.len();
    }
    matches
}

/// 将单个字符折叠并写入双版本字符数组与 origins。
fn push_folded_char(
    ch: char,
    item_index: usize,
    char_offset: usize,
    lower: &mut Vec<char>,
    exact: &mut Vec<char>,
    origins: &mut Vec<Option<CharOrigin>>,
) {
    for c in fold_char(ch, true) {
        exact.push(c);
        let mut lc = c.to_lowercase();
        let low = match (lc.next(), lc.next()) {
            (Some(single), None) => single,
            _ => c,
        };
        lower.push(low);
        origins.push(Some(CharOrigin {
            item_index,
            char_offset,
        }));
    }
}

/// 处理行尾断词连字符与拉丁/CJK 行界空格规则。
fn apply_line_boundary(
    items: &[TextItem],
    item_idx: usize,
    lower: &mut Vec<char>,
    exact: &mut Vec<char>,
    origins: &mut Vec<Option<CharOrigin>>,
) {
    let item = &items[item_idx];
    if !item.has_eol || item_idx + 1 >= items.len() {
        return;
    }
    let next_first = items[item_idx + 1].text.chars().next();
    let cur_last = item.text.chars().last();
    if cur_last == Some('-') && next_first.is_some_and(|c| c.is_ascii_alphabetic()) {
        lower.pop();
        exact.pop();
        origins.pop();
    } else if lower.last().is_some_and(|&c| c != ' ')
        && !cur_last.is_some_and(is_search_cjk)
    {
        lower.push(' ');
        exact.push(' ');
        origins.push(None);
    }
}

/// 将命中区间回溯为按 `item_index` 排序的片段列表与原文。
fn materialize_match(index: &PageSearchIndex, start: usize, end: usize) -> Option<PageSearchMatch> {
    let mut spans: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for origin in index.origins[start..end].iter().flatten() {
        spans
            .entry(origin.item_index)
            .and_modify(|(lo, hi)| {
                *lo = (*lo).min(origin.char_offset);
                *hi = (*hi).max(origin.char_offset);
            })
            .or_insert((origin.char_offset, origin.char_offset));
    }
    if spans.is_empty() {
        return None;
    }
    let fragments: Vec<SearchFragment> = spans
        .into_iter()
        .map(|(item_index, (lo, hi))| SearchFragment {
            item_index,
            start: lo,
            end: hi + 1,
        })
        .collect();
    let mut text = String::new();
    for (i, frag) in fragments.iter().enumerate() {
        if i > 0 && index.items[fragments[i - 1].item_index].has_eol {
            text.push('\n');
        }
        let s: String = index.items[frag.item_index]
            .text
            .chars()
            .skip(frag.start)
            .take(frag.end - frag.start)
            .collect();
        text.push_str(&s);
    }
    Some(PageSearchMatch { fragments, text })
}

/// 折叠单个字符：去除组合音标、兼容全角拉丁转半角与大小写处理。
fn fold_char(ch: char, preserve_case: bool) -> Vec<char> {
    let code = ch as u32;
    if is_combining_mark(code) {
        return Vec::new();
    }
    let norm = if (0xFF01..=0xFF5E).contains(&code) {
        char::from_u32(code - 0xFEE0).unwrap_or(ch)
    } else if code == 0x3000 {
        ' '
    } else {
        ch
    };
    if preserve_case {
        vec![norm]
    } else {
        let mut lc = norm.to_lowercase();
        match (lc.next(), lc.next()) {
            (Some(single), None) => vec![single],
            _ => vec![norm],
        }
    }
}

/// 判断字符是否为需要忽略的组合音标。
fn is_combining_mark(code: u32) -> bool {
    matches!(
        code,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
    )
}

/// 判断字符是否属于搜索行界规则中的 CJK 字符。
fn is_search_cjk(ch: char) -> bool {
    let c = ch as u32;
    (0x3040..=0x30FF).contains(&c)
        || (0x3400..=0x9FFF).contains(&c)
        || (0xF900..=0xFAFF).contains(&c)
}

/// 校验命中两侧是否满足全字边界。
fn is_whole_word(hay: &[char], start: usize, len: usize) -> bool {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let left_ok = start == 0 || !is_word(hay[start - 1]);
    let end = start + len;
    let right_ok = end >= hay.len() || !is_word(hay[end]);
    left_ok && right_ok
}

/// 在字符切片中查找子切片首次出现位置。
fn find_slice(hay: &[char], needle: &[char]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}
