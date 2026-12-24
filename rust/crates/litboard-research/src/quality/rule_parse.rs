//! 兼容 MCP 的期刊筛查语法，保留自定义字段 A+ 等取值。

use super::{Comparison, Criterion, Field, Flag, Rule};
use crate::ResearchError;
use regex::{Captures, Regex};
use std::sync::LazyLock;

static IF_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:IF|IMF|影响因子)\s*(>=|<=|>|<|=)\s*(\d+(?:\.\d+)?)$").unwrap()
});
static JCR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(SCI|SCIE|SSCI)\s+)?(?:JCR\s*[:：-]?\s*)?(?:Q([1-4])(?:\s*[-~至到]\s*Q?([1-4]))?|([1-4一二三四])(?:\s*[-~至到]\s*([1-4一二三四]))?\s*区)$").unwrap()
});
static CAS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:中科院|CAS)\s*[:：-]?\s*(?:([1-4一二三四])(?:\s*[-~至到]\s*([1-4一二三四]))?\s*区?|([1-4一二三四]{2,4})\s*区)$").unwrap()
});
static XR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:新锐|XR)\s*[:：-]?\s*(?:([1-4一二三四])(?:\s*[-~至到]\s*([1-4一二三四]))?\s*区?|([1-4一二三四]{2,4})\s*区)$").unwrap()
});
static CCF_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^CCF\s*[:：-]?\s*(?:([ABC])(?:\s*[-~至到]\s*([ABC]))?|([ABC]{2,3})|T([1-3])(?:\s*[-~至到]\s*T?([1-3]))?)$").unwrap()
});
static TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([a-zA-Z0-9_]+)\s*[:：=]\s*(.+)$").unwrap());

/// 空串禁用筛选，其余表达式在任何请求前完成解析。
pub(in crate::quality) fn parse_rule(expression: &str) -> Result<Option<Rule>, ResearchError> {
    let expression = expression.trim();
    if expression.is_empty() {
        return Ok(None);
    }
    let mut clauses = Vec::new();
    for part in expression.split([',', '，', '|', ';', '；']) {
        let mut atoms = Vec::new();
        for piece in split_and(part).into_iter().filter(|s| !s.trim().is_empty()) {
            atoms.extend(parse_atom(piece)?);
        }
        if !atoms.is_empty() {
            clauses.push(atoms);
        }
    }
    if clauses.is_empty() {
        return Err(ResearchError::InvalidInput(
            "journal_rank 不能为空条件".into(),
        ));
    }
    Ok(Some(Rule {
        expression: expression.into(),
        clauses,
    }))
}

/// 普通加号或 & 连接条件；A+ 这样的目录值保持完整。
fn split_and(text: &str) -> Vec<&str> {
    let chars: Vec<_> = text.char_indices().collect();
    let mut start = 0;
    let mut parts = Vec::new();
    for (i, &(offset, ch)) in chars.iter().enumerate() {
        if ch == '&' || (ch == '+' && separates_plus(&chars, i)) {
            parts.push(&text[start..offset]);
            start = offset + ch.len_utf8();
        }
    }
    parts.push(&text[start..]);
    parts
}

/// 区分条件连接加号与目录等级中的加号。
fn separates_plus(chars: &[(usize, char)], index: usize) -> bool {
    let before = index.checked_sub(1).and_then(|i| chars.get(i)).map(|p| p.1);
    let after = chars.get(index + 1).map(|p| p.1);
    let tag_grade = index >= 2
        && matches!(chars[index - 2].1, ':' | '：' | '=')
        && before.is_some_and(|c| c.is_ascii_alphanumeric());
    (before.is_some_and(char::is_whitespace) && after.is_some_and(char::is_whitespace))
        || (after.is_some_and(|c| !c.is_whitespace()) && !tag_grade)
}

/// 解析单个期刊等级条件为匹配规则。
fn parse_atom(piece: &str) -> Result<Vec<Criterion>, ResearchError> {
    let text = piece.split_whitespace().collect::<Vec<_>>().join(" ");
    let upper = text.to_uppercase();
    if let Some(flag) = boolean_alias(&upper) {
        return Ok(vec![Criterion::Flag(flag)]);
    }
    if matches!(upper.as_str(), "SCIE" | "SSCI" | "AHCI" | "ESCI") {
        return Ok(vec![Criterion::In(Field::Wos, vec![upper])]);
    }
    if let Some(m) = IF_RE.captures(&text) {
        return compare_if(&m);
    }
    if let Some(criterion) = parse_rank_zone(&text) {
        return Ok(vec![criterion]);
    }
    if let Some(m) = JCR_RE.captures(&text) {
        return jcr_zones(&text, &m);
    }
    if let Some(m) = TAG_RE.captures(&text) {
        return Ok(vec![Criterion::Tag(
            m[1].to_lowercase(),
            m[2].trim().to_owned(),
        )]);
    }
    Err(ResearchError::InvalidInput(
        "无法识别期刊等级条件，支持中科院1区、JCR Q1、CCF A、EI、北大核心、IF>=5 或 sjtu:A+ 等"
            .into(),
    ))
}

/// 解析中科院、新锐和 CCF 的分区或目录范围。
fn parse_rank_zone(text: &str) -> Option<Criterion> {
    for (pattern, field) in [(&*CAS_RE, Field::Cas), (&*XR_RE, Field::Xr)] {
        if let Some(m) = pattern.captures(text) {
            return Some(Criterion::In(field, zones(&m, "", "区")));
        }
    }
    CCF_RE.captures(text).map(|m| Criterion::In(Field::Ccf, ccf_zones(&m)))
}

/// 解析影响因子比较运算符及有限阈值。
fn compare_if(m: &Captures<'_>) -> Result<Vec<Criterion>, ResearchError> {
    let number = m[2]
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| ResearchError::InvalidInput("影响因子条件数值无效".into()))?;
    let cmp = match &m[1] {
        ">" => Comparison::Greater,
        ">=" => Comparison::GreaterEqual,
        "<" => Comparison::Less,
        "<=" => Comparison::LessEqual,
        _ => Comparison::Equal,
    };
    Ok(vec![Criterion::If(cmp, number)])
}

/// 将评级收录目录及顶刊别名转换为布尔条件。
fn boolean_alias(value: &str) -> Option<Flag> {
    Some(match value {
        "SCI" => Flag::Sci,
        "TOP" | "顶刊" => Flag::Top,
        "CAS TOP" | "CAS:TOP" | "CAS-TOP" | "中科院TOP" | "中科院 TOP" | "中科院:TOP"
        | "中科院：TOP" => Flag::CasTop,
        "XR TOP" | "XR:TOP" | "XR-TOP" | "新锐TOP" | "新锐 TOP" | "新锐:TOP" | "新锐：TOP" => {
            Flag::XrTop
        }
        "EI" | "EII" => Flag::Ei,
        "PKU" | "北大核心" | "中文核心" => Flag::Pku,
        "CSSCI" | "南大核心" | "C刊" => Flag::Cssci,
        "CSCD" => Flag::Cscd,
        "ISTIC" | "科技核心" | "中国科技核心" => Flag::Istic,
        "NI" | "NATURE INDEX" | "自然指数" => Flag::Ni,
        _ => return None,
    })
}

/// 将中文或阿拉伯分区数字统一为整数。
fn digit(value: char) -> u8 {
    match value {
        '一' | '1' => 1,
        '二' | '2' => 2,
        '三' | '3' => 3,
        '四' | '4' => 4,
        _ => unreachable!(),
    }
}

/// 将分区范围展开为带指定前后缀的等级列表。
fn zone_range(start: &str, end: Option<&str>, prefix: &str, suffix: &str) -> Vec<String> {
    let lo = digit(start.chars().next().unwrap());
    let hi = digit(end.unwrap_or(start).chars().next().unwrap());
    (lo.min(hi)..=lo.max(hi))
        .map(|n| format!("{prefix}{n}{suffix}"))
        .collect()
}

/// 将连续分区数字或区间展开为匹配等级。
fn zones(m: &Captures<'_>, prefix: &str, suffix: &str) -> Vec<String> {
    if let Some(group) = m.get(3) {
        return group
            .as_str()
            .chars()
            .map(|ch| format!("{prefix}{}{suffix}", digit(ch)))
            .collect();
    }
    zone_range(&m[1], m.get(2).map(|v| v.as_str()), prefix, suffix)
}

/// 解析 CCF 字母及 T 级目录范围。
fn ccf_zones(m: &Captures<'_>) -> Vec<String> {
    if let Some(start) = m.get(4) {
        return zone_range(start.as_str(), m.get(5).map(|v| v.as_str()), "T", "");
    }
    if let Some(group) = m.get(3) {
        return group
            .as_str()
            .to_ascii_uppercase()
            .chars()
            .map(|v| v.to_string())
            .collect();
    }
    let start = m[1].to_ascii_uppercase().as_bytes()[0];
    let end = m
        .get(2)
        .map_or(start, |v| v.as_str().to_ascii_uppercase().as_bytes()[0]);
    (start.min(end)..=start.max(end))
        .map(|v| char::from(v).to_string())
        .collect()
}

/// 解析 JCR 分区及附加收录类别条件。
fn jcr_zones(text: &str, m: &Captures<'_>) -> Result<Vec<Criterion>, ResearchError> {
    let zones = if let Some(q) = m.get(2) {
        zone_range(q.as_str(), m.get(3).map(|v| v.as_str()), "Q", "")
    } else {
        let upper = text.to_ascii_uppercase();
        if !upper.contains("JCR") && !upper.contains("SCI") {
            return Err(ResearchError::InvalidInput(
                "区号缺少体系前缀，请使用中科院1区或 JCR Q1".into(),
            ));
        }
        zone_range(&m[4], m.get(5).map(|v| v.as_str()), "Q", "")
    };
    let mut atoms = vec![Criterion::In(Field::Jcr, zones)];
    if let Some(prefix) = m.get(1) {
        let upper = prefix.as_str().to_ascii_uppercase();
        atoms.push(if upper == "SCI" {
            Criterion::Flag(Flag::Sci)
        } else {
            Criterion::In(Field::Wos, vec![upper])
        });
    }
    Ok(atoms)
}
