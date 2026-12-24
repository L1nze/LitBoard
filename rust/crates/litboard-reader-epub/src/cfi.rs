//! EPUB CFI 排序、解析与三层回退链（CFI -> textAnchor -> 章节定位兜底）。

use crate::EpubChapter;
use crate::xhtml::TextNode;
use litboard_reader_core::TextAnchor;
use std::cmp::Ordering;

#[path = "cfi_legacy.rs"]
mod legacy;

/// textAnchor 跨章回退最大扫描章节数（对齐 `js/epub.js`）。
const MAX_FALLBACK_CHAPTERS: usize = 300;

/// 文本节点序列中的命中范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnchorRange {
    /// 起始文本节点下标。
    pub start_node: usize,
    /// 起始节点内字符偏移。
    pub start_offset: usize,
    /// 结束文本节点下标。
    pub end_node: usize,
    /// 结束节点内字符偏移。
    pub end_offset: usize,
}

/// 位置解析采用的命中来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionSource {
    /// 直接经 CFI 解析命中。
    Cfi,
    /// 旧 CFI 失效后经 textAnchor 命中。
    TextAnchor,
    /// 回落到指定章节或书首兜底。
    ChapterFallback,
}

/// 位置解析结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocation {
    /// 0 基 spine 章节索引。
    pub chapter_index: usize,
    /// 命中的文本节点区间（若定位到具体片段）。
    pub range: Option<AnchorRange>,
    /// 命中所走的回退层级。
    pub source: ResolutionSource,
}

/// 生成与 `js/epub.js` 等价的 CFI 排序键（提取 `!` 前数字步长并补零）。
pub fn cfi_sort_key(cfi: &str) -> Option<String> {
    let head = cfi.split('!').next()?;
    let nums = extract_slash_numbers(head);
    if nums.is_empty() {
        return None;
    }
    let parts: Vec<String> = nums.into_iter().map(|n| format!("{n:05}")).collect();
    Some(parts.join("."))
}

/// 按阅读顺序比较两个 EPUB CFI。
pub fn compare_cfi(a: &str, b: &str) -> Ordering {
    match (cfi_sort_key(a), cfi_sort_key(b)) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(ka), Some(kb)) => ka.cmp(&kb).then_with(|| a.cmp(b)),
    }
}

/// 构造章节内指定字符区间的标准 EPUB CFI。
pub fn build_chapter_cfi(spine_index: usize, id: &str, start: usize, end: usize) -> String {
    let step = (spine_index + 1) * 2;
    let assertion = if id.is_empty() {
        String::new()
    } else {
        format!("[{id}]")
    };
    if end > start {
        format!("epubcfi(/6/{step}{assertion}!/4/2/1:{start},/4/2/1:{end})")
    } else {
        format!("epubcfi(/6/{step}{assertion}!/4/2/1:{start})")
    }
}

/// 在单章文本节点序列中查找 `TextAnchor`（精确串 + 前后缀校验，支持 offset 提示）。
pub fn find_anchor_range(nodes: &[TextNode], anchor: &TextAnchor) -> Option<AnchorRange> {
    if anchor.exact.is_empty() || nodes.is_empty() {
        return None;
    }
    let mut full = Vec::new();
    let mut offsets = Vec::with_capacity(nodes.len());
    for node in nodes {
        offsets.push(full.len());
        full.extend(node.data.chars());
    }
    let exact: Vec<char> = anchor.exact.chars().collect();
    let prefix: Vec<char> = anchor.prefix.chars().collect();
    let suffix: Vec<char> = anchor.suffix.chars().collect();

    if let Some(hint) = anchor.offset
        && matches_at(&full, hint, &exact, &prefix, &suffix)
    {
        return Some(to_anchor_range(&offsets, hint, hint + exact.len()));
    }
    for at in 0..=full.len().saturating_sub(exact.len()) {
        if matches_at(&full, at, &exact, &prefix, &suffix) {
            return Some(to_anchor_range(&offsets, at, at + exact.len()));
        }
    }
    relaxed_anchor(&full, &exact, &prefix, &suffix).map(|(start, end)| to_anchor_range(&offsets, start, end))
}

/// 兼容旧文本锚中的行内节点空白。
fn relaxed_anchor(full: &[char], exact: &[char], prefix: &[char], suffix: &[char]) -> Option<(usize, usize)> {
    if !exact.iter().any(|c| c.is_whitespace()) { return None; }
    let trim = |text: &[char]| text.iter().copied().filter(|c| !c.is_whitespace()).collect::<Vec<_>>();
    let (indices, text): (Vec<_>, Vec<_>) = full.iter().copied().enumerate().filter(|(_, c)| !c.is_whitespace()).unzip();
    let (exact, prefix, suffix) = (trim(exact), trim(prefix), trim(suffix));
    if exact.is_empty() { return None; }
    let at = (0..=text.len().saturating_sub(exact.len())).find(|&at| matches_at(&text, at, &exact, &prefix, &suffix))?;
    Some((indices[at], indices[at + exact.len() - 1] + 1))
}

/// 执行三层定位回退：CFI -> textAnchor（跨章上限 300）-> 章节/书首兜底。
pub fn resolve_location(
    chapters: &[EpubChapter],
    cfi: Option<&str>,
    text_anchor: Option<&TextAnchor>,
    fallback_chapter: Option<usize>,
) -> ResolvedLocation {
    if let Some(cfi) = cfi.filter(|s| !s.trim().is_empty())
        && let Some(location) = try_resolve_cfi(chapters, cfi, text_anchor)
    {
        return location;
    }
    if let Some(anchor) = text_anchor.filter(|a| !a.exact.is_empty()) {
        for (chapter_index, ch) in chapters.iter().take(MAX_FALLBACK_CHAPTERS).enumerate() {
            if let Some(range) = find_anchor_range(&ch.text_nodes, anchor) {
                return ResolvedLocation { chapter_index, range: Some(range), source: ResolutionSource::TextAnchor };
            }
        }
    }
    ResolvedLocation {
        chapter_index: fallback_chapter.filter(|&idx| idx < chapters.len()).unwrap_or(0),
        range: None,
        source: ResolutionSource::ChapterFallback,
    }
}

/// 解析整章字符锚或旧版节点锚。
fn try_resolve_cfi(chapters: &[EpubChapter], cfi: &str, anchor: Option<&TextAnchor>) -> Option<ResolvedLocation> {
    let inner = cfi.trim().strip_prefix("epubcfi(")?.strip_suffix(')')?;
    let (spine, local) = inner.split_once('!').unwrap_or((inner, ""));
    let chapter_index = resolve_spine_index(chapters, spine)?;
    let ch = chapters.get(chapter_index)?;
    let range = if local.is_empty() {
        if inner.contains('!') || anchor.is_some_and(|a| !a.exact.is_empty()) { return None; }
        None
    } else {
        let (start, end) = flat_offsets(local).filter(|&(s, _)| anchor_agrees(ch, anchor, s))
            .or_else(|| legacy::offsets(ch, local).filter(|&(s, _)| anchor_agrees(ch, anchor, s)))?;
        let total: usize = ch.text_nodes.iter().map(|n| n.data.chars().count()).sum();
        if start > total || end > total { return None; }
        let offsets = node_char_offsets(&ch.text_nodes);
        (!offsets.is_empty()).then(|| to_anchor_range(&offsets, start, end))
    };
    Some(ResolvedLocation { chapter_index, range, source: ResolutionSource::Cfi })
}

/// 检查 CFI 处仍存在对应引文。
fn anchor_agrees(ch: &EpubChapter, anchor: Option<&TextAnchor>, start: usize) -> bool {
    let Some(anchor) = anchor.filter(|a| !a.exact.is_empty()) else { return true };
    let actual: String = ch.text_nodes.iter().flat_map(|n| n.data.chars())
        .skip(start).take(anchor.exact.chars().count() * 2).collect();
    let exact = anchor.exact.split_whitespace().collect::<Vec<_>>().join(" ");
    actual.split_whitespace().collect::<Vec<_>>().join(" ").starts_with(&exact)
}

/// 优先解析章节断言，再用包目录步长。
fn resolve_spine_index(chapters: &[EpubChapter], spine_part: &str) -> Option<usize> {
    let steps = extract_slash_numbers(spine_part);
    if steps.first() != Some(&6) { return None; }
    if spine_part.contains('[') || spine_part.contains(']') {
        let (l, r) = (spine_part.find('[')?, spine_part.find(']')?);
        if r <= l { return None; }
        let id = &spine_part[l + 1..r];
        if let Some(pos) = chapters.iter().position(|c| c.id == id) { return Some(pos); }
    }
    let step = *steps.get(1)?;
    if step < 2 || step % 2 != 0 { return None; }
    chapters.iter().position(|c| c.spine_index == step / 2 - 1)
}

/// 解码当前版本的整章字符偏移。
fn flat_offsets(local: &str) -> Option<(usize, usize)> {
    let parse = |part: &str| part.strip_prefix("/4/2/1:")?.parse::<usize>().ok();
    let (start, end) = local.split_once(',').unwrap_or((local, local));
    let (start, end) = (parse(start)?, parse(end)?);
    (end >= start).then_some((start, end))
}

/// 提取 `/N` 形式的全部数字步长。
fn extract_slash_numbers(s: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > start
                && let Ok(n) = s[start..end].parse::<usize>()
            {
                out.push(n);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// 检查在指定字符索引处精确串与前后缀是否同时匹配。
fn matches_at(full: &[char], at: usize, exact: &[char], prefix: &[char], suffix: &[char]) -> bool {
    if at + exact.len() > full.len() || &full[at..at + exact.len()] != exact {
        return false;
    }
    if !prefix.is_empty() {
        let start = at.saturating_sub(prefix.len());
        if &full[start..at] != prefix {
            return false;
        }
    }
    if !suffix.is_empty() {
        let end = (at + exact.len() + suffix.len()).min(full.len());
        if &full[at + exact.len()..end] != suffix {
            return false;
        }
    }
    true
}

/// 预计算每个文本节点在整章字符流中的起始偏移。
fn node_char_offsets(nodes: &[TextNode]) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(nodes.len());
    let mut total = 0usize;
    for n in nodes {
        offsets.push(total);
        total += n.data.chars().count();
    }
    offsets
}

/// 将整章起止字符偏移换算回 `(start_node, start_offset, end_node, end_offset)`。
fn to_anchor_range(offsets: &[usize], start: usize, end: usize) -> AnchorRange {
    let mut s = 0usize;
    while s + 1 < offsets.len() && offsets[s + 1] <= start {
        s += 1;
    }
    let mut e = s;
    while e + 1 < offsets.len() && offsets[e + 1] < end {
        e += 1;
    }
    AnchorRange {
        start_node: s,
        start_offset: start.saturating_sub(offsets[s]),
        end_node: e,
        end_offset: end.saturating_sub(offsets[e]),
    }
}
