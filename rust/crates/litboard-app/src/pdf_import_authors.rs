//! PDF 中英文作者名分隔与姓名格式整理。

use super::{clean_cjk_whitespace, layout};

/// 判断是否为平台或软件生成的占位作者。
pub(super) fn is_placeholder_author(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "" | "cnki" | "知网" | "admin" | "administrator" | "user" | "unknown"
            | "author" | "authors" | "microsoft" | "latex" | "ieee" | "elsevier" | "springer" | "acrobat"
    )
}

/// 剥离 IEEE 会员头衔、作者序号前缀和机构角标。
pub(super) fn strip_author_titles(value: &str) -> String {
    let mut cleaned = value.to_owned();
    for title in [
        ", Graduate Student Member, IEEE", ", Student Member, IEEE", ", Senior Member, IEEE",
        ", Life Fellow, IEEE", ", Fellow, IEEE", ", Member, IEEE",
        "Graduate Student Member, IEEE", "Student Member, IEEE", "Senior Member, IEEE",
        "Life Fellow, IEEE", "Fellow, IEEE", "Member, IEEE",
    ] {
        cleaned = cleaned.replace(title, "");
    }
    let trimmed = cleaned.trim();
    let trimmed = trimmed.strip_prefix("and ").or_else(|| trimmed.strip_prefix("AND "))
        .or_else(|| trimmed.strip_prefix("& ")).unwrap_or(trimmed);
    trimmed.replace(" and ", "; ").replace(" & ", "; ")
}

/// 中文上标按姓名边界分割，西文保留 Last, First 形式。
pub(super) fn split_authors(value: &str) -> Vec<String> {
    if is_placeholder_author(value) { return Vec::new(); }
    let value = clean_cjk_whitespace(&strip_author_titles(value));
    if value.chars().any(layout::is_cjk) { return split_chinese_authors(&value); }
    value.split([';', '；', '、', '，']).flat_map(split_western_group).collect()
}

/// 按分隔符和作者上标切分中文姓名并过滤噪声。
fn split_chinese_authors(value: &str) -> Vec<String> {
    value.split(|c: char| c.is_ascii_digit() || matches!(c, ',' | '，' | ';' | '；' | '、') || is_superscript(c))
        .map(clean_cjk_whitespace).map(|name| name.trim_matches([' ', '.', '．']).to_owned())
        .filter(|name| (2..=6).contains(&name.chars().count()) && name.chars().all(|c| layout::is_cjk(c) || c == '·'))
        .collect()
}

/// 识别作者姓名旁的数字上标和脚注符号。
fn is_superscript(c: char) -> bool {
    matches!(c, '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹' | '*' | '∗' | '†' | '‡')
}

/// 以分号或多个完整姓名分隔作者；保留姓氏、名字之间的逗号。
fn split_western_group(group: &str) -> Vec<String> {
    let group = group.trim();
    let parts: Vec<_> = group.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
    let names: Vec<String> = if parts.len() > 1 && parts.iter().all(|name| name.split_whitespace().count() >= 2) {
        parts.into_iter().map(str::to_owned).collect()
    } else if parts.len() > 2 && parts.len().is_multiple_of(2)
        && parts.iter().step_by(2).all(|name| name.split_whitespace().count() == 1) {
        parts.as_chunks::<2>().0.iter().map(|pair| pair.join(", ")).collect()
    } else {
        vec![group.to_owned()]
    };
    names.into_iter().map(|name| {
        let name = strip_ordinal_prefix(name.trim());
        name.trim_end_matches(|c: char| c.is_ascii_digit() || is_superscript(c) || matches!(c, ',' | ' '))
            .trim().to_owned()
    }).filter(|s| !s.is_empty() && s.chars().count() <= 80 && !is_placeholder_author(s) && !layout::author_band_noise(s))
        .map(|name| normalize_western_author(&name)).collect()
}

/// 去除会议作者行常见的 `1st` / `2nd` 序数前缀。
fn strip_ordinal_prefix(name: &str) -> &str {
    let Some((first, rest)) = name.split_once(char::is_whitespace) else { return name; };
    let lower = first.to_ascii_lowercase();
    let is_ord = ["st", "nd", "rd", "th"].iter().any(|s| {
        lower.strip_suffix(s).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    if is_ord { rest.trim_start() } else { name }
}

/// 规范化常见西文全大写姓氏（LIU Suzhen → Liu, Suzhen）。
fn normalize_western_author(name: &str) -> String {
    if let Some((surname, given)) = name.split_once(' ')
        && !name.contains(',') && surname.chars().filter(|c| c.is_alphabetic()).count() >= 2
        && surname.chars().all(|c| c.is_uppercase() || matches!(c, '-' | '\'')) {
        let mut chars = surname.chars();
        if let Some(first) = chars.next() { return format!("{first}{}, {}", chars.as_str().to_lowercase(), given.trim()); }
    }
    name.to_owned()
}
