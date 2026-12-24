//! 全文匹配器与高亮片段生成：编译 FTS5 锚点、核验正则并精准保留全词边界外侧上下文。

pub use crate::fold::{fold_text, has_cjk_char, has_cjk_pages};
pub(crate) use crate::fold::is_latin;

use crate::fts_anchor::candidate_match;
use regex::Regex;

/// 全文检索匹配模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MatchMode {
    /// 子串匹配（默认）。
    #[default]
    Substring,
    /// 全词边界匹配。
    Word,
}

/// 已编译的全文匹配器，复用 FTS5 候选表达式、核验正则与片段高亮。
pub struct FulltextMatcher {
    cjk: bool,
    fts_match: Option<String>,
    probe: Option<char>,
    parts: Vec<String>,
    literal_cjk: Option<String>,
    plain: Regex,
    wrapped: Regex,
}

impl FulltextMatcher {
    /// 编译全文查询匹配器；空查询返回 `None`。
    pub fn new(query: &str, mode: MatchMode) -> Option<Self> {
        let needle = fold_text(query).trim().to_owned();
        if needle.is_empty() {
            return None;
        }
        let cjk = needle.chars().any(has_cjk_char);
        let probe = needle
            .chars()
            .find(|&c| has_cjk_char(c))
            .or_else(|| needle.chars().find(|&c| !c.is_whitespace() && c != '-' && c != '\u{2010}'))
            .and_then(|c| c.to_lowercase().next());
        let parts = split_query_parts(&needle);
        let plain = compile_page_pattern(&parts, mode, false)?;
        let wrapped = compile_page_pattern(&parts, mode, true)?;
        let fts_match = candidate_match(&needle);
        let literal_cjk = (mode == MatchMode::Substring && needle.chars().all(has_cjk_char)).then_some(needle);
        Some(Self { cjk, fts_match, probe, parts, literal_cjk, plain, wrapped })
    }

    /// 返回查询是否含 CJK 字符。
    pub fn is_cjk(&self) -> bool {
        self.cjk
    }

    /// 返回 FTS5 trigram `MATCH` 表达式；CJK 或短词返回 `None`（走回退扫描）。
    pub fn fts_match(&self) -> Option<&str> {
        self.fts_match.as_deref()
    }

    /// 核验单页原文是否命中。
    pub fn matches_page(&self, raw: &str) -> bool {
        if raw.is_empty() || !self.passes_probe(raw) {
            return false;
        }
        let text = fold_text(raw);
        if let Some(literal) = &self.literal_cjk {
            return text.contains(literal);
        }
        let re = if text.contains('\n') { &self.wrapped } else { &self.plain };
        re.is_match(&text)
    }

    /// 核验单页原文并返回带 `⟪...⟫` 标记的高亮片段。
    pub fn snippet_for_page(&self, raw: &str) -> Option<String> {
        if raw.is_empty() || !self.passes_probe(raw) {
            return None;
        }
        let text = fold_text(raw);
        if let Some(literal) = &self.literal_cjk {
            let start = text.find(literal)?;
            return Some(render_snippet(&text, start, start + literal.len(), literal));
        }
        let re = if text.contains('\n') { &self.wrapped } else { &self.plain };
        let caps = re.captures(&text)?;
        let (start, end) = inner_match_bounds(&caps)?;
        Some(snippet_around(&text, start, end, &caps, &self.parts))
    }

    /// 快速首字符探针过滤。
    fn passes_probe(&self, raw: &str) -> bool {
        let Some(p) = self.probe else { return true };
        raw.chars().any(|c| c.to_lowercase().next() == Some(p))
    }
}

/// 按 `[-\u2010\n]` 将折叠查询切分为交替的普通段与分隔符。
fn split_query_parts(needle: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    for ch in needle.chars() {
        if ch == '-' || ch == '\u{2010}' || ch == '\n' {
            parts.push(std::mem::take(&mut cur));
            parts.push(ch.to_string());
        } else {
            cur.push(ch);
        }
    }
    parts.push(cur);
    parts
}

/// 编译普通页或含断词换行标记页的核验正则。
fn compile_page_pattern(parts: &[String], mode: MatchMode, wrapped: bool) -> Option<Regex> {
    let mut pat = String::from("(?i)");
    for (idx, part) in parts.iter().enumerate() {
        if idx % 2 == 0 {
            pat.push('(');
            pat.push_str(&segment_pattern(part, wrapped));
            pat.push(')');
        } else if part == "\n" {
            pat.push_str("([-\u{2010}\\n]?)");
        } else if wrapped {
            pat.push_str(&format!("(?:{}|\\n)", regex::escape(part)));
        } else {
            pat.push_str(&regex::escape(part));
        }
    }
    if mode == MatchMode::Word {
        pat = format!(
            "(?i)(?:^|[^\\p{{Latin}}\\p{{M}}\\p{{Nd}}_\\n])(?:{})(?:$|[^\\p{{Latin}}\\p{{M}}\\p{{Nd}}_\\n])",
            &pat[4..]
        );
    }
    Regex::new(&pat).ok()
}

/// 为普通词段生成可跨 `\n` 匹配的正则片段。
fn segment_pattern(segment: &str, wrapped: bool) -> String {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for ch in segment.chars() {
        if wrapped && prev.is_some_and(is_latin) && is_latin(ch) {
            out.push_str("\\n?");
        }
        out.push_str(&regex::escape(&ch.to_string()));
        prev = Some(ch);
    }
    out
}

/// 计算内部捕获组覆盖的精确起止字节边界（避免 `MatchMode::Word` 吞掉两侧空格或标点）。
fn inner_match_bounds(caps: &regex::Captures<'_>) -> Option<(usize, usize)> {
    let mut start: Option<usize> = None;
    let mut end: Option<usize> = None;
    for idx in 1..caps.len() {
        if let Some(m) = caps.get(idx) {
            start = Some(start.map_or(m.start(), |s| s.min(m.start())));
            end = Some(end.map_or(m.end(), |e| e.max(m.end())));
        }
    }
    match (start, end) {
        (Some(s), Some(e)) => Some((s, e)),
        _ => caps.get(0).map(|m| (m.start(), m.end())),
    }
}

/// 在折叠文本中生成带 `⟪...⟫` 标记的 ±40 字符片段。
fn snippet_around(
    text: &str,
    match_start: usize,
    match_end: usize,
    caps: &regex::Captures<'_>,
    parts: &[String],
) -> String {
    let mut marked = String::new();
    let mut cap_idx = 1usize;
    for (idx, part) in parts.iter().enumerate() {
        if idx % 2 == 1 && part != "\n" {
            marked.push_str(part);
        } else if let Some(m) = caps.get(cap_idx) {
            marked.push_str(&m.as_str().replace('\n', ""));
            cap_idx += 1;
        }
    }
    render_snippet(text, match_start, match_end, &marked)
}

/// 投影片段两侧各四十个字符。
fn render_snippet(text: &str, start: usize, end: usize, marked: &str) -> String {
    let before_start = text[..start].char_indices().rev().nth(39).map_or(0, |(i, _)| i);
    let after = &text[end..];
    let after_end = after.char_indices().nth(40).map_or(after.len(), |(i, _)| i);
    let lead = if before_start > 0 { "…" } else { "" };
    let tail = if after_end < after.len() { "…" } else { "" };
    let before = text[before_start..start].replace('\n', "");
    let after = after[..after_end].replace('\n', "");
    format!("{lead}{before}⟪{marked}⟫{after}{tail}")
}
