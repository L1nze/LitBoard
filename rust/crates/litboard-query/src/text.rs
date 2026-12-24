//! 查询文本规范化、正则及日期比较。

use crate::{CmpOp, QueryError};
use icu_normalizer::DecomposingNormalizer;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// NFKD 折叠仅用于检索，保留文献原文字段。
pub(crate) fn normalize(raw: &str) -> String {
    DecomposingNormalizer::new_nfkd()
        .normalize(raw)
        .chars()
        .filter_map(|c| match c {
            '\u{0300}'..='\u{036f}' | '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' => None,
            '‘' | '’' | '‚' | '‛' => Some('\''),
            '“' | '”' | '„' | '‟' | '«' | '»' => Some('"'),
            _ => Some(c),
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// 版本化正则保留原始模式，反序列化后按需编译一次。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryRegex {
    /// 原始模式。
    pub source: String,
    #[serde(skip)]
    compiled: OnceLock<Option<Regex>>,
}

impl PartialEq for QueryRegex {
    /// 按原始正则模式判断两个查询正则是否相等。
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}
impl Eq for QueryRegex {}

impl QueryRegex {
    /// 校验并编译正则，同时保留原始模式。
    pub(crate) fn parse(source: String) -> Result<Self, QueryError> {
        let re = build_regex(&source).map_err(|e| QueryError(format!("无效正则：{e}")))?;
        Ok(Self {
            source,
            compiled: OnceLock::from(Some(re)),
        })
    }
    /// 复用或按需编译正则以判断文本是否匹配。
    pub(crate) fn matches(&self, raw: &str) -> bool {
        self.compiled
            .get_or_init(|| build_regex(&self.source).ok())
            .as_ref()
            .is_some_and(|re| re.is_match(raw))
    }
}

/// 编译忽略大小写的检索正则。
fn build_regex(source: &str) -> Result<Regex, regex::Error> {
    RegexBuilder::new(source).case_insensitive(true).build()
}

/// 查询日期采用 UTC 日界线，与旧版 Date.UTC 一致。
pub(crate) fn date_start(raw: &str) -> Option<i64> {
    let parts: Vec<_> = raw.split('-').collect();
    if parts.is_empty()
        || parts.len() > 3
        || parts[0].len() != 4
        || parts.iter().skip(1).any(|p| p.len() != 2)
    {
        return None;
    }
    let year: i64 = parts[0].parse().ok()?;
    let month: i64 = parts.get(1).map_or(Some(1), |m| m.parse().ok())?;
    let day: i64 = parts.get(2).map_or(Some(1), |d| d.parse().ok())?;
    if day < 1 || day > days_in_month(year, month)? {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    Some((era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468) * 86_400_000)
}

/// 依据公历闰年规则返回指定月份天数。
fn days_in_month(year: i64, month: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let index = usize::try_from(month - 1).ok()?;
    days.get(index).copied()
}

/// 按UTC日界线判断时间戳是否满足日期比较。
pub(crate) fn date_matches(actual: Option<i64>, op: CmpOp, raw: &str) -> bool {
    let (Some(at), Some(start)) = (actual, date_start(raw)) else {
        return false;
    };
    let end = start + 86_400_000;
    match op {
        CmpOp::Eq => (start..end).contains(&at),
        CmpOp::Gt => at >= end,
        CmpOp::Ge => at >= start,
        CmpOp::Lt => at < start,
        CmpOp::Le => at < end,
    }
}

/// 去除详情栏复制的 DOI 标签和解析器前缀。
pub(crate) fn doi_search_value(raw: &str) -> String {
    let raw = raw.trim();
    let stripped = if raw.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("doi")) {
        let tail = &raw[3..];
        if tail.starts_with(char::is_whitespace) || tail.starts_with([':', '：']) {
            tail.trim_start()
                .trim_start_matches([':', '：'])
                .trim_start()
        } else {
            raw
        }
    } else {
        raw
    };
    litboard_model::normalize_doi(stripped)
}
