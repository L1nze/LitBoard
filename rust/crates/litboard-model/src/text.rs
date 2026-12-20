//! 文本清洗、创作者解析、日期与 DOI 归一化（对齐 `js/model.js`）。

use litboard_protocol::CreatorSnapshot;
use std::collections::HashSet;

const PUBLISHER_NAMES: &[&str] = &[
    "elsevier", "elsevier sci ltd", "elsevier science bv", "elsevier b.v.", "elsevier ltd",
    "springer", "springer berlin heidelberg", "springer berlin", "springer international publishing",
    "springer nature", "springer singapore", "springer us", "wiley", "wiley blackwell", "wiley-vch",
    "john wiley & sons", "john wiley and sons", "taylor & francis", "taylor and francis",
    "mdpi", "mdpi ag", "ieee", "ieee computer society", "academic press", "nature publishing group",
    "oxford university press", "cambridge university press", "sage publications", "frontiers",
    "plos", "public library of science", "bmj group", "iop publishing", "aip publishing",
];

const ORG_HINTS: &[&str] = &[
    "university", "institute", "institut", "college", "academy", "hospital", "corporation",
    "company", "association", "society", "committee", "commission", "organization", "organisation",
    "consortium", "department", "division", "group", "center", "centre", "laborator", "council",
    "bureau", "agency", "foundation", "press", "大学", "学院", "研究院", "研究所", "协会",
    "委员会", "学会", "公司", "集团", "中心", "医院", "出版社", "实验室",
];

/// 清洗出版商名冒充期刊名的噪声值。
pub fn clean_venue(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return String::new();
    }
    let norm = trimmed.trim_end_matches([',', '.', '；', ';', '：', ':', '。', ' ']).trim();
    let lower = norm.to_lowercase();
    if PUBLISHER_NAMES.contains(&lower.as_str()) {
        return String::new();
    }
    if lower.len() <= 22 && ["elsevier", "springer", "wiley", "taylor & francis"].iter().any(|p| lower.starts_with(p)) {
        return String::new();
    }
    norm.to_owned()
}

/// 剥离 `doi:` 与 `doi.org/` 前缀并裁剪空白。
pub fn normalize_doi(raw: &str) -> String {
    let s = raw.trim();
    let lower = s.to_ascii_lowercase();
    for prefix in [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi.org/",
        "dx.doi.org/",
        "doi:",
    ] {
        if lower.starts_with(prefix) {
            return s[prefix.len()..].trim().to_owned();
        }
    }
    s.to_owned()
}

/// 判断标签是否为噪声标签（`/unread`、`no doi found`、星标符号）。
pub fn is_noise_tag(raw: &str) -> bool {
    let t = raw.trim();
    let lower = t.to_lowercase();
    lower == "/unread" || lower.contains("no doi found") || t.chars().any(|c| "★☆⭐🌟✨✦✧✩✪✫✬✭✮✯✰".contains(c))
}

/// 去重并剔除空白与噪声标签。
pub fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    tags.iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !is_noise_tag(s) && seen.insert((*s).to_owned()))
        .map(str::to_owned)
        .collect()
}

/// 校验并归一化 `YYYY` / `YYYY-MM` / `YYYY-MM-DD` 日期串。
pub fn normalize_date(raw: &str) -> String {
    let s = raw.trim();
    let parts: Vec<&str> = s.split('-').collect();
    if parts.is_empty() || parts.len() > 3 || parts[0].len() != 4 {
        return String::new();
    }
    let Ok(year) = parts[0].parse::<i64>() else { return String::new() };
    if !(1000..=3000).contains(&year) {
        return String::new();
    }
    if parts.len() >= 2 {
        if parts[1].len() != 2 {
            return String::new();
        }
        let Ok(month) = parts[1].parse::<u32>() else { return String::new() };
        if !(1..=12).contains(&month) {
            return String::new();
        }
        if parts.len() == 3 {
            if parts[2].len() != 2 {
                return String::new();
            }
            let Ok(day) = parts[2].parse::<u32>() else { return String::new() };
            if day < 1 || day > days_in_month(year, month) {
                return String::new();
            }
        }
    }
    s.to_owned()
}

/// 计算指定年月的天数（含闰年）。
fn days_in_month(year: i64, month: u32) -> u32 {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 将旧作者姓名字符串解析为结构化创作者。
pub fn parse_creator_name(raw: &str) -> Option<CreatorSnapshot> {
    let trimmed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        return None;
    }
    if let Some((family, rest)) = trimmed.split_once(',') {
        let fam = family.trim().to_owned();
        let giv = rest.replace(',', " ").split_whitespace().collect::<Vec<_>>().join(" ");
        return Some(if fam.is_empty() {
            CreatorSnapshot { creator_type: "author".into(), family: "".into(), given: "".into(), name: giv }
        } else {
            CreatorSnapshot { creator_type: "author".into(), family: fam, given: giv, name: "".into() }
        });
    }
    let tokens: Vec<&str> = trimmed.split(' ').collect();
    if tokens.len() == 1 {
        return Some(CreatorSnapshot { creator_type: "author".into(), family: trimmed, given: "".into(), name: "".into() });
    }
    let lower = trimmed.to_lowercase();
    if ORG_HINTS.iter().any(|h| lower.contains(h)) || lower.split_whitespace().any(|w| matches!(w, "inc" | "ltd" | "llc")) {
        return Some(CreatorSnapshot { creator_type: "author".into(), family: "".into(), given: "".into(), name: trimmed });
    }
    Some(CreatorSnapshot {
        creator_type: "author".into(),
        family: tokens.last().copied().unwrap_or_default().to_owned(),
        given: tokens[..tokens.len() - 1].join(" "),
        name: String::new(),
    })
}

/// 将创作者列表中 author 角色投影为兼容 `authors` 字符串数组。
pub fn authors_from_creators(creators: &[CreatorSnapshot]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for c in creators.iter().filter(|c| c.creator_type == "author") {
        let disp = if !c.name.is_empty() {
            c.name.clone()
        } else if !c.family.is_empty() && !c.given.is_empty() {
            format!("{}, {}", c.family, c.given)
        } else if !c.family.is_empty() {
            c.family.clone()
        } else {
            c.given.clone()
        };
        if !disp.is_empty() && seen.insert(disp.clone()) {
            out.push(disp);
        }
    }
    out
}

/// 校验 `[A-Za-z0-9_-]{1,120}` 合法标识。
pub fn valid_id(raw: &str) -> bool {
    !raw.is_empty() && raw.len() <= 120 && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 校验 64 位十六进制指纹并返回小写形式。
pub fn normalize_hex64(raw: &str) -> String {
    let t = raw.trim().to_ascii_lowercase();
    if t.len() == 64 && t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) { t } else { String::new() }
}
