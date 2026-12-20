//! 全文检索文本折叠与字符分类：西文软/硬连字符断行标记、CJK 空白折叠与 Latin 判定。

use regex::Regex;
use std::sync::OnceLock;

/// 判断字符是否属于可折叠间隔的中日韩字符范围。
pub fn has_cjk_char(ch: char) -> bool {
    let c = ch as u32;
    (0x3040..=0x30FF).contains(&c)
        || (0x3400..=0x4DBF).contains(&c)
        || (0x4E00..=0x9FFF).contains(&c)
        || (0xF900..=0xFAFF).contains(&c)
        || (0xFF66..=0xFF9F).contains(&c)
        || (0x20000..=0x313FF).contains(&c)
}

/// 判断页数组中是否包含任意 CJK 字符（返回 1 或 0，对齐 `has_cjk` 列）。
pub fn has_cjk_pages(pages: &[String]) -> i64 {
    i64::from(pages.iter().any(|p| p.chars().any(has_cjk_char)))
}

/// 对文本执行西文软/硬连字符断行标记与空白/CJK 间隔归一化。
pub fn fold_text(raw: &str) -> String {
    let cleaned = if raw.contains('\u{00ad}') {
        remove_soft_hyphens(raw)
    } else {
        raw.to_owned()
    };
    if !cleaned.contains('-') && !cleaned.contains('\u{2010}') {
        return fold_spaces(&cleaned);
    }
    split_hard_breaks(&cleaned)
        .into_iter()
        .map(|seg| fold_spaces(&seg))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 折叠空白并删除 CJK 字符相邻的间隔空白。
fn fold_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let has_cjk = chars.iter().copied().any(has_cjk_char);
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            let prev = out.chars().last();
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            let next = chars.get(i).copied();
            let near_cjk = has_cjk
                && (prev.is_some_and(has_cjk_char) || next.is_some_and(has_cjk_char));
            if !near_cjk {
                out.push(' ');
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// 删除拉丁字母之间的软连字符（含随后的行尾折行空白）。
fn remove_soft_hyphens(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\u{00ad}' && out.chars().last().is_some_and(is_latin) {
            let mut j = i;
            while j < chars.len() && chars[j] == '\u{00ad}' {
                j += 1;
            }
            let after_wrap = skip_required_wrap(&chars, j).unwrap_or(j);
            if chars.get(after_wrap).copied().is_some_and(is_latin) {
                i = after_wrap;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// 按拉丁字母间的行尾硬连字符 `[-\u2010]` 切分为片段（稍后用 `\n` 拼接）。
fn split_hard_breaks(raw: &str) -> Vec<String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if (chars[i] == '-' || chars[i] == '\u{2010}')
            && cur.chars().last().is_some_and(is_latin)
            && let Some(after) = skip_required_wrap(&chars, i + 1)
            && chars.get(after).copied().is_some_and(is_latin)
        {
            parts.push(std::mem::take(&mut cur));
            i = after;
            continue;
        }
        cur.push(chars[i]);
        i += 1;
    }
    parts.push(cur);
    parts
}

/// 跳过必须包含至少一个换行符的折行空白序列。
fn skip_required_wrap(chars: &[char], mut i: usize) -> Option<usize> {
    while i < chars.len() && matches!(chars[i], ' ' | '\t' | '\u{00a0}') {
        i += 1;
    }
    if i < chars.len() && matches!(chars[i], '\r' | '\n' | '\u{2028}' | '\u{2029}') {
        i += 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        Some(i)
    } else {
        None
    }
}

/// 判断字符是否为拉丁字母（使用缓存正则匹配 Unicode Latin 脚本）。
pub(crate) fn is_latin(ch: char) -> bool {
    static LATIN_RE: OnceLock<Regex> = OnceLock::new();
    if ch.is_ascii_alphabetic() {
        return true;
    }
    if ch.is_ascii() {
        return false;
    }
    let re = LATIN_RE.get_or_init(|| Regex::new(r"\p{Latin}").expect("valid regex"));
    let mut buf = [0u8; 4];
    re.is_match(ch.encode_utf8(&mut buf))
}
