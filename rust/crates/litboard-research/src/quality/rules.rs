//! 归一化期刊等级及匹配条件，兼容 MCP 的析取范式。

#[path = "rule_parse.rs"]
mod parse;
pub(super) use parse::parse_rule;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Rank {
    pub matched: bool,
    pub issn: String,
    pub journal_name: String,
    pub jcr: String,
    pub cas: String,
    pub cas_top: bool,
    pub xr: String,
    pub xr_top: bool,
    pub impact_factor: Option<f64>,
    pub wos_core: String,
    pub ccf: String,
    pub ei: bool,
    pub pku: bool,
    pub cssci: bool,
    pub cscd: bool,
    pub istic: String,
    pub tags: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy)]
enum Flag {
    Sci,
    Top,
    CasTop,
    XrTop,
    Ei,
    Pku,
    Cssci,
    Cscd,
    Istic,
    Ni,
}

#[derive(Debug, Clone, Copy)]
enum Field {
    Jcr,
    Cas,
    Xr,
    Ccf,
    Wos,
}

#[derive(Debug, Clone, Copy)]
enum Comparison {
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
    Equal,
}

#[derive(Debug, Clone)]
enum Criterion {
    Flag(Flag),
    In(Field, Vec<String>),
    If(Comparison, f64),
    Tag(String, String),
}

pub(super) struct Rule {
    pub expression: String,
    clauses: Vec<Vec<Criterion>>,
}

impl Rule {
    /// 判断已命中期刊是否满足任一完整筛查子句。
    pub(super) fn matches(&self, rank: &Rank) -> bool {
        rank.matched
            && self
                .clauses
                .iter()
                .any(|clause| clause.iter().all(|atom| atom.matches(rank)))
    }
}

impl Criterion {
    /// 按条件类型判断期刊等级、指标或标签是否达标。
    fn matches(&self, rank: &Rank) -> bool {
        match self {
            Self::Flag(flag) => flag.matches(rank),
            Self::In(field, targets) => field.matches(rank, targets),
            Self::If(op, target) => rank
                .impact_factor
                .is_some_and(|value| op.matches(value, *target)),
            Self::Tag(key, target) => rank
                .tags
                .get(key)
                .is_some_and(|actual| actual.to_lowercase() == target.to_lowercase()),
        }
    }
}

impl Flag {
    /// 判断期刊是否具有指定收录或顶刊标记。
    fn matches(self, rank: &Rank) -> bool {
        match self {
            Self::Sci => {
                rank.wos_core.to_ascii_uppercase().contains("SCI")
                    || !rank.jcr.is_empty()
                    || !rank.cas.is_empty()
            }
            Self::Top => rank.cas_top || rank.xr_top,
            Self::CasTop => rank.cas_top,
            Self::XrTop => rank.xr_top,
            Self::Ei => rank.ei,
            Self::Pku => rank.pku,
            Self::Cssci => rank.cssci,
            Self::Cscd => rank.cscd,
            Self::Istic => !rank.istic.is_empty(),
            Self::Ni => rank.tags.get("nij").is_some_and(|v| !v.is_empty()),
        }
    }
}

impl Field {
    /// 判断评级分区或收录字段是否匹配目标等级。
    fn matches(self, rank: &Rank, targets: &[String]) -> bool {
        let value = match self {
            Self::Jcr => &rank.jcr,
            Self::Cas => &rank.cas,
            Self::Xr => &rank.xr,
            Self::Ccf => &rank.ccf,
            Self::Wos => return matches_wos(rank, targets),
        };
        targets.iter().any(|t| t.eq_ignore_ascii_case(value))
    }
}

/// 匹配 WOS 收录类别及对应评级标签。
fn matches_wos(rank: &Rank, targets: &[String]) -> bool {
    let tokens = rank
        .wos_core
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '/'));
    tokens
        .clone()
        .any(|token| targets.iter().any(|t| t.eq_ignore_ascii_case(token)))
        || targets.iter().any(|t| {
            rank.tags
                .get(&t.to_ascii_lowercase())
                .is_some_and(|v| !v.is_empty())
        })
}

impl Comparison {
    /// 按指定比较运算符判断影响因子是否达标。
    fn matches(self, value: f64, target: f64) -> bool {
        match self {
            Self::Greater => value > target,
            Self::GreaterEqual => value >= target,
            Self::Less => value < target,
            Self::LessEqual => value <= target,
            Self::Equal => value == target,
        }
    }
}

impl Rank {
    /// 保留 MCP 徽章顺序，只有目录字段时亦给出可见达标标记。
    pub(super) fn badge(&self) -> String {
        let mut parts = Vec::new();
        if !self.cas.is_empty() {
            parts.push(zone_badge("中科院", &self.cas, self.cas_top));
        } else if !self.xr.is_empty() {
            parts.push(zone_badge("新锐", &self.xr, self.xr_top));
        }
        if !self.jcr.is_empty() {
            parts.push(format!("JCR {}", self.jcr));
        }
        if !self.ccf.is_empty() {
            parts.push(format!("CCF {}", self.ccf));
        }
        if let Some(ifactor) = self.impact_factor {
            parts.push(format!("IF {ifactor}"));
        }
        self.append_catalog_badges(&mut parts);
        if parts.is_empty() && !self.wos_core.is_empty() {
            parts.push(self.wos_core.clone());
        }
        if parts.is_empty() && Flag::Ni.matches(self) {
            parts.push("Nature Index".into());
        }
        if parts.is_empty() {
            parts.push("期刊等级达标".into());
        }
        parts.truncate(4);
        parts.join(" / ")
    }

    /// 保持各收录目录的展示顺序及科技核心的展示条件。
    fn append_catalog_badges(&self, parts: &mut Vec<String>) {
        for (label, enabled) in [
            ("EI", self.ei),
            ("北大核心", self.pku),
            ("CSSCI", self.cssci),
            ("CSCD", self.cscd),
        ] {
            if enabled {
                parts.push(label.to_owned());
            }
        }
        if !self.istic.is_empty() && parts.len() < 3 {
            let label = if matches!(self.istic.to_uppercase().as_str(), "Y" | "YES" | "1" | "是") {
                "科技核心".into()
            } else {
                format!("ISTIC {}", self.istic)
            };
            parts.push(label);
        }
    }
}

/// 生成带评级体系、分区及顶刊标记的徽章。
fn zone_badge(system: &str, zone: &str, top: bool) -> String {
    format!("{system}{zone}{}", if top { " Top" } else { "" })
}
