//! SciGreat 与 EasyScholar 返回字段的统一归一化。

use super::{
    config::{RankConfig, contains_secret},
    refs::normalize_issn,
    rules::Rank,
};
use regex::Regex;
use serde_json::{Map, Value};
use std::sync::LazyLock;

static QUARTILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)Q([1-4])").unwrap());
static ZONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([1-4])\s*区").unwrap());
static CCF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:CCF\s*[-:：]?\s*)?(T[1-3]|[ABC])\b").unwrap());

/// SciGreat 非空数据对象表示查到期刊。
pub(super) fn scigreat(data: &Value) -> Rank {
    let Some(data) = data.as_object().filter(|d| !d.is_empty()) else {
        return Rank::default();
    };
    let mut rank = Rank {
        matched: true,
        issn: normalize_issn(&text(get(data, "issn"))).unwrap_or_default(),
        journal_name: text(get(data, "journal")),
        jcr: quartile(get(data, "jcr")),
        cas: zone(get(data, "cas")),
        cas_top: truthy(get(data, "cas_top")),
        xr: zone(get(data, "xr")),
        xr_top: truthy(get(data, "xr_top")),
        impact_factor: number(get(data, "imf")),
        wos_core: text(get(data, "wos_core")),
        ccf: ccf(get(data, "ccf")),
        ei: truthy(get(data, "ei")),
        pku: truthy(get(data, "pku")),
        cssci: truthy(get(data, "cssci")),
        cscd: truthy(get(data, "cscd")),
        istic: nonempty_text(get(data, "istic")),
        tags: tags(data),
    };
    if rank.istic.is_empty() && truthy(get(data, "kjhx")) {
        rank.istic = "Y".into();
    }
    rank
}

/// select 与 all 合并，all 比选中目录包含更多官方字段。
pub(super) fn easyscholar(payload: &Value, name: &str) -> Rank {
    let official = &payload["data"]["officialRank"];
    let mut info = official["select"].as_object().cloned().unwrap_or_default();
    if let Some(all) = official["all"].as_object() {
        info.extend(all.clone());
    }
    if !info.values().any(truthy) {
        return Rank::default();
    }
    let up = first(&info, "sciUp", "sciBase");
    Rank {
        matched: true,
        journal_name: name.into(),
        jcr: quartile(first(&info, "sci", "ssci")),
        cas: zone(up),
        cas_top: truthy(get(&info, "sciUpTop")) || text(up).to_ascii_lowercase().contains("top"),
        xr: zone(get(&info, "xr")),
        xr_top: truthy(get(&info, "xr_top")),
        impact_factor: number(first(&info, "sciif", "imf")),
        wos_core: wos(&info),
        ccf: ccf(get(&info, "ccf")),
        ei: truthy(first(&info, "eii", "ei")),
        pku: truthy(get(&info, "pku")),
        cssci: truthy(get(&info, "cssci")),
        cscd: truthy(get(&info, "cscd")),
        istic: nonempty_text(first(&info, "zhongguokejihexin", "istic")),
        tags: tags(&info),
        ..Rank::default()
    }
}

/// 缓存只保存归一化指标，不保存原始渠道响应。
pub(super) fn redact_rank(rank: &mut Rank, config: &RankConfig) {
    rank.tags
        .retain(|key, value| !contains_secret(key, config) && !contains_secret(value, config));
    for field in [
        &mut rank.issn,
        &mut rank.journal_name,
        &mut rank.jcr,
        &mut rank.cas,
        &mut rank.xr,
        &mut rank.wos_core,
        &mut rank.ccf,
        &mut rank.istic,
    ] {
        if contains_secret(field, config) {
            field.clear();
        }
    }
    if rank
        .impact_factor
        .is_some_and(|value| contains_secret(&value.to_string(), config))
    {
        rank.impact_factor = None;
    }
}

/// 收集有实际值的评级字段作为规范化标签。
fn tags(data: &Map<String, Value>) -> std::collections::BTreeMap<String, String> {
    data.iter()
        .filter(|(_, v)| truthy(v))
        .map(|(k, v)| (k.to_lowercase(), text(v)))
        .collect()
}

/// 读取评级字段，缺失时返回空值。
fn get<'a>(data: &'a Map<String, Value>, key: &str) -> &'a Value {
    data.get(key).unwrap_or(&Value::Null)
}

/// 优先取非空有效评级字段，否则使用兼容字段。
fn first<'a>(data: &'a Map<String, Value>, a: &str, b: &str) -> &'a Value {
    if truthy(get(data, a)) {
        get(data, a)
    } else {
        get(data, b)
    }
}

/// 汇总期刊被 Web of Science 收录的类别。
fn wos(data: &Map<String, Value>) -> String {
    [
        ("sci", "SCIE"),
        ("ssci", "SSCI"),
        ("ahci", "AHCI"),
        ("esci", "ESCI"),
    ]
    .into_iter()
    .filter_map(|(field, name)| truthy(get(data, field)).then_some(name))
    .collect::<Vec<_>>()
    .join(",")
}

/// 将评级标量转换为去除首尾空白的文本。
fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        Value::Bool(v) => v.to_string(),
        _ => String::new(),
    }
}

/// 判断评级字段是否具有有效肯定值。
fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(v) => *v,
        Value::Number(n) => n.as_f64().is_some_and(|v| v != 0.0),
        Value::String(s) => !matches!(
            s.trim().to_lowercase().as_str(),
            "" | "0" | "false" | "no" | "none" | "null" | "n" | "否" | "无" | "-"
        ),
        _ => false,
    }
}

/// 仅将具有有效值的评级字段转换为文本。
fn nonempty_text(value: &Value) -> String {
    if truthy(value) {
        text(value)
    } else {
        String::new()
    }
}

/// 解析有限数值指标并排除布尔值。
fn number(value: &Value) -> Option<f64> {
    if value.is_boolean() {
        return None;
    }
    text(value).parse::<f64>().ok().filter(|v| v.is_finite())
}

/// 提取并规范化 JCR 分区等级。
fn quartile(value: &Value) -> String {
    QUARTILE
        .captures(&text(value))
        .map(|m| format!("Q{}", &m[1]))
        .unwrap_or_default()
}
/// 提取并规范化四级期刊分区。
fn zone(value: &Value) -> String {
    ZONE.captures(&text(value))
        .map(|m| format!("{}区", &m[1]))
        .unwrap_or_default()
}
/// 提取并统一 CCF 目录等级。
fn ccf(value: &Value) -> String {
    CCF.captures(&nonempty_text(value))
        .map(|m| m[1].to_ascii_uppercase())
        .unwrap_or_default()
}
