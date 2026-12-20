//! EPUB CFI 排序、解析与三层回退链（CFI -> textAnchor -> 章节定位兜底）。

use crate::EpubChapter;
use crate::xhtml::TextNode;
use litboard_reader_core::TextAnchor;
use std::cmp::Ordering;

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
    None
}

/// 执行三层定位回退：CFI -> textAnchor（跨章上限 300）-> 章节/书首兜底。
pub fn resolve_location(
    chapters: &[EpubChapter],
    cfi: Option<&str>,
    text_anchor: Option<&TextAnchor>,
    fallback_chapter: Option<usize>,
) -> ResolvedLocation {
    if let Some(cfi_str) = cfi.filter(|s| !s.trim().is_empty())
        && let Some(loc) = try_resolve_cfi(chapters, cfi_str)
    {
        return loc;
    }
    if let Some(anchor) = text_anchor.filter(|a| !a.exact.is_empty()) {
        for ch in chapters.iter().take(MAX_FALLBACK_CHAPTERS) {
            if let Some(range) = find_anchor_range(&ch.text_nodes, anchor) {
                return ResolvedLocation {
                    chapter_index: ch.spine_index,
                    range: Some(range),
                    source: ResolutionSource::TextAnchor,
                };
            }
        }
    }
    let chapter_index = fallback_chapter
        .filter(|&idx| idx < chapters.len())
        .unwrap_or(0);
    ResolvedLocation {
        chapter_index,
        range: None,
        source: ResolutionSource::ChapterFallback,
    }
}

/// 尝试直接解析 CFI（支持 ID 断言匹配与 `/6/step` spine 步长回退，校验字符偏移合法）。
fn try_resolve_cfi(chapters: &[EpubChapter], cfi: &str) -> Option<ResolvedLocation> {
    let inner = cfi
        .trim()
        .strip_prefix("epubcfi(")?
        .strip_suffix(')')?;
    let (spine_part, local_part) = inner.split_once('!')?;
    let chapter_index = resolve_spine_index(chapters, spine_part)?;
    let ch = chapters.get(chapter_index)?;
    let total_chars: usize = ch.text_nodes.iter().map(|n| n.data.chars().count()).sum();
    let (start_off, end_off) = parse_local_offsets(local_part)?;
    if start_off > total_chars || end_off > total_chars {
        return None;
    }
    let offsets = node_char_offsets(&ch.text_nodes);
    let range = if offsets.is_empty() {
        None
    } else {
        Some(to_anchor_range(&offsets, start_off, end_off.max(start_off)))
    };
    Some(ResolvedLocation {
        chapter_index,
        range,
        source: ResolutionSource::Cfi,
    })
}

/// 解析 `!` 之前的 spine 章节下标（优先匹配 `[id]` 断言，再按偶数步长定位；畸形括号直接判失效）。
fn resolve_spine_index(chapters: &[EpubChapter], spine_part: &str) -> Option<usize> {
    if spine_part.contains('[') || spine_part.contains(']') {
        let (Some(l), Some(r)) = (spine_part.find('['), spine_part.find(']')) else {
            return None;
        };
        if r <= l {
            return None;
        }
        let id = &spine_part[l + 1..r];
        if let Some(pos) = chapters.iter().position(|c| c.id == id) {
            return Some(pos);
        }
        let nums = extract_slash_numbers(spine_part);
        let step = *nums.get(1)?;
        if step >= 2 && step % 2 == 0 {
            let idx = (step / 2) - 1;
            if idx < chapters.len() {
                return Some(idx);
            }
        }
        return None;
    }
    let nums = extract_slash_numbers(spine_part);
    let step = *nums.get(1)?;
    if step >= 2 && step % 2 == 0 && (step / 2) - 1 < chapters.len() {
        Some((step / 2) - 1)
    } else {
        None
    }
}

/// 解析 CFI `!` 之后的单点或范围字符偏移。
fn parse_local_offsets(local: &str) -> Option<(usize, usize)> {
    let parts: Vec<&str> = local.split(',').collect();
    if parts.len() == 1 {
        let off = parse_colon_offset(parts[0])?;
        return Some((off, off));
    }
    let start = parse_colon_offset(parts[0]).or_else(|| parse_colon_offset(parts[1]))?;
    let end = parse_colon_offset(parts[parts.len() - 1]).unwrap_or(start);
    Some((start, end))
}

/// 提取路径段末尾 `:offset` 数字（无冒号时默认 0）。
fn parse_colon_offset(seg: &str) -> Option<usize> {
    if let Some((_, tail)) = seg.rsplit_once(':') {
        let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    } else if seg.contains('/') {
        Some(0)
    } else {
        None
    }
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
