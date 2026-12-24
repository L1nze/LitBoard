//! PDF 中英文作者名分隔与姓名格式整理。

use super::{clean_cjk_whitespace, layout};

/// 中文上标按姓名边界分割，西文保留 Last, First 形式。
pub(super) fn split_authors(value: &str) -> Vec<String> {
    let value = clean_cjk_whitespace(value);
    if value.chars().any(layout::is_cjk) { return split_chinese_authors(&value); }
    value.replace(" and ", ";").split([';', '；', '、', '，']).flat_map(split_western_group).collect()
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
        name.trim_end_matches(|c: char| c.is_ascii_digit() || is_superscript(c)).trim().to_owned()
    }).filter(|s| !s.is_empty() && s.chars().count() <= 80 && !layout::author_band_noise(s))
        .map(|name| normalize_western_author(&name)).collect()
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
