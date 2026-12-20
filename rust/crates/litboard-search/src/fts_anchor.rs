//! FTS5 trigram 候选锚点生成器：为西文长词与行尾断词变体构造 MATCH 表达式。

use crate::matcher::{has_cjk_char, is_latin};
use std::collections::BTreeSet;

/// 选择最长的 FTS5 trigram 锚点表达式；含 CJK 或无长度≥3 词元时返回 `None`。
pub(crate) fn candidate_match(needle: &str) -> Option<String> {
    if needle.chars().any(has_cjk_char) || needle.contains('\0') {
        return None;
    }
    let mut tokens: Vec<Vec<char>> = needle
        .split([' ', '\n'])
        .map(anchor_chars)
        .filter(|chars| chars.len() >= 3)
        .collect();
    if tokens.is_empty() {
        return None;
    }
    tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
    tokens.truncate(3);
    let clauses: Vec<String> = tokens.iter().map(|t| token_anchors(t)).collect();
    Some(clauses.join(" AND "))
}

/// 去除词首可能跨行的连字符。
fn anchor_chars(token: &str) -> Vec<char> {
    let mut chars = token.chars();
    if let (Some(first), Some(second)) = (chars.next(), chars.next())
        && (first == '-' || first == '\u{2010}')
        && is_latin(second)
    {
        return token.chars().skip(1).collect();
    }
    token.chars().collect()
}

/// 对长词取首尾各 12 字符锚点，防止常见前缀耗尽候选上限。
fn token_anchors(chars: &[char]) -> String {
    let first = token_match(&chars[..chars.len().min(12)]);
    if chars.len() <= 12 {
        return first;
    }
    let tail: String = chars[chars.len() - 12..].iter().collect();
    let tail_chars = anchor_chars(&tail);
    if tail_chars.len() >= 3 {
        format!("{first} AND {}", token_match(&tail_chars))
    } else {
        first
    }
}

/// 生成包含连续词段与首个行尾断词变体的 FTS5 OR 子句。
fn token_match(chars: &[char]) -> String {
    let mut terms = BTreeSet::new();
    terms.insert(chars.iter().collect::<String>());
    let mut prefix = String::new();
    prefix.push(chars[0]);
    for i in 1..chars.len() {
        if is_latin(chars[i - 1])
            && (is_latin(chars[i]) || chars[i] == '-' || chars[i] == '\u{2010}')
        {
            add_break_terms(&mut terms, &prefix, chars[i]);
        }
        prefix.push(chars[i]);
    }
    let quoted: Vec<String> = terms
        .into_iter()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect();
    format!("({})", quoted.join(" OR "))
}

/// 展开单个潜在断点的 trigram 前缀项。
fn add_break_terms(terms: &mut BTreeSet<String>, prefix: &str, next: char) {
    if prefix.chars().count() >= 2 {
        for mark in ['-', '\u{2010}', '\u{00ad}'] {
            terms.insert(format!("{prefix}{mark}"));
        }
        return;
    }
    for gap in ['\n', '\r', ' ', '\t', '\u{00a0}', '\u{2028}', '\u{2029}'] {
        terms.insert(format!("{prefix}-{gap}"));
        terms.insert(format!("{prefix}\u{2010}{gap}"));
        if is_latin(next) {
            terms.insert(format!("{prefix}\u{00ad}{gap}"));
        }
    }
    if is_latin(next) {
        terms.insert(format!("{prefix}\u{00ad}{next}"));
        terms.insert(format!("{prefix}\u{00ad}\u{00ad}"));
    }
}
