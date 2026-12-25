//! 期刊分区查询适配：统一支持 SciGreat 与 EasyScholar 并映射为 `JournalRankSnapshot`。

use crate::{HttpRequest, HttpTransport, IntegrationError};
use litboard_protocol::JournalRankSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// 期刊分区数据源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JournalRankProvider {
    /// SciGreat 期刊分区接口。
    #[default]
    SciGreat,
    /// EasyScholar 期刊等级开放接口。
    EasyScholar,
}

/// 期刊分区查询参数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalQuery {
    /// 目标数据源。
    pub provider: JournalRankProvider,
    /// 期刊名称。
    pub journal: String,
    /// 可选 ISSN 列表（SciGreat 优先使用）。
    pub issn: Vec<String>,
    /// 接口 API Key / SecretKey。
    pub api_key: String,
    /// 当前查询时间戳（毫秒）。
    pub now_ms: i64,
}

/// 判断分区快照是否包含至少一项有效等级或影响因子数据。
pub fn has_journal_rank_data(r: &JournalRankSnapshot) -> bool {
    [&r.jcr, &r.cas, &r.cas_top, &r.xr, &r.xr_top, &r.beihe].iter().any(|s| !s.trim().is_empty())
        || r.imf.is_some_and(|v| v.is_finite() && v > 0.0) || r.jci.is_some_and(|v| v.is_finite() && v > 0.0)
}

/// 期刊分区查询服务。
#[derive(Debug, Default)]
pub struct JournalRankService;

impl JournalRankService {
    /// 查询期刊分区并标准化为 `JournalRankSnapshot`。
    pub fn query<T: HttpTransport>(
        transport: &mut T,
        query: &JournalQuery,
    ) -> Result<JournalRankSnapshot, IntegrationError> {
        if query.api_key.trim().is_empty() {
            return Err(IntegrationError::InvalidInput("请先配置期刊分区 API Key".into()));
        }
        match query.provider {
            JournalRankProvider::SciGreat => query_scigreat(transport, query),
            JournalRankProvider::EasyScholar => query_easyscholar(transport, query),
        }
    }
}

/// 调用 SciGreat 接口并解析首个匹配结果。
fn query_scigreat<T: HttpTransport>(
    transport: &mut T,
    query: &JournalQuery,
) -> Result<JournalRankSnapshot, IntegrationError> {
    let journal = query.journal.trim();
    if journal.is_empty() && query.issn.is_empty() {
        return Err(IntegrationError::InvalidInput("请提供期刊名称或 ISSN".into()));
    }
    let mut item = serde_json::Map::new();
    if !query.issn.is_empty() {
        item.insert("issn".into(), json!(query.issn));
    }
    if !journal.is_empty() {
        item.insert("journal".into(), json!([journal]));
    }
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".into(), format!("Bearer {}", query.api_key));
    headers.insert("Content-Type".into(), "application/json".into());
    let resp = transport.send(HttpRequest {
        method: "POST".into(),
        url: "https://api.scigreat.com/info/getrank".into(),
        headers,
        body: serde_json::to_vec(&Value::Array(vec![Value::Object(item)])).unwrap_or_default(),
    })?;
    if !resp.is_success() {
        return Err(IntegrationError::Http(format!("SciGreat 请求失败（HTTP {}）", resp.status)));
    }
    parse_scigreat_rank(resp.text()?, query.now_ms)
}

/// 解析 SciGreat JSON（兼容 `/results/0/data` 嵌套与直接对象）为 `JournalRankSnapshot`。
fn parse_scigreat_rank(body: &str, now_ms: i64) -> Result<JournalRankSnapshot, IntegrationError> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| IntegrationError::Decode(format!("SciGreat 返回无效 JSON：{e}")))?;
    if let Some(code) = val.get("code").and_then(Value::as_i64) && code != 200 {
        let msg = val.get("message").and_then(Value::as_str).unwrap_or("查询失败");
        return Err(IntegrationError::Http(format!("SciGreat 错误（{code}）：{msg}")));
    }
    let first = val.pointer("/results/0/data").filter(|v| v.is_object())
        .or_else(|| val.pointer("/results/0").filter(|v| v.is_object()))
        .or_else(|| val.pointer("/data/0").filter(|v| v.is_object()))
        .ok_or_else(|| IntegrationError::Decode("SciGreat 未返回期刊记录".into()))?;
    let rank = JournalRankSnapshot {
        abbr: str_fields(first, &["abbr"]), jcr: str_fields(first, &["jcr", "sci"]),
        cas: str_fields(first, &["cas", "sciUp", "sciBase"]),
        cas_top: str_fields(first, &["cas_top", "casTop", "sciUpTop"]),
        xr: str_fields(first, &["xr", "ccf"]), xr_top: str_fields(first, &["xr_top", "xrTop"]),
        beihe: str_fields(first, &["pku", "pku_core", "beihe", "beida_core", "core"]),
        imf: first.get("imf").or_else(|| first.get("sciif")).and_then(as_f64_loose),
        jci: first.get("jci").and_then(as_f64_loose), updated_at: Some(now_ms),
    };
    if !has_journal_rank_data(&rank) { return Err(IntegrationError::Decode("未找到该期刊的分区信息".into())); }
    Ok(rank)
}

/// 调用 EasyScholar 开放接口并解析官方分级。
fn query_easyscholar<T: HttpTransport>(
    transport: &mut T,
    query: &JournalQuery,
) -> Result<JournalRankSnapshot, IntegrationError> {
    let journal = query.journal.trim();
    if journal.is_empty() {
        return Err(IntegrationError::InvalidInput("请提供期刊名称".into()));
    }
    let url = format!(
        "https://www.easyscholar.cc/open/getPublicationRank?secretKey={}&publicationName={}",
        percent_encode(query.api_key.trim()),
        percent_encode(journal)
    );
    let resp = transport.send(HttpRequest {
        method: "GET".into(),
        url,
        headers: BTreeMap::new(),
        body: Vec::new(),
    })?;
    if !resp.is_success() {
        return Err(IntegrationError::Http(format!("EasyScholar 请求失败（HTTP {}）", resp.status)));
    }
    parse_easyscholar_rank(resp.text()?, query.now_ms)
}

/// 解析 EasyScholar JSON 为 `JournalRankSnapshot`。
fn parse_easyscholar_rank(body: &str, now_ms: i64) -> Result<JournalRankSnapshot, IntegrationError> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| IntegrationError::Decode(format!("EasyScholar 返回无效 JSON：{e}")))?;
    if val.get("code").and_then(Value::as_i64) != Some(200) {
        let msg = val.get("msg").and_then(Value::as_str).unwrap_or("查询失败");
        return Err(IntegrationError::Http(format!("EasyScholar 错误：{msg}")));
    }
    let official = val.pointer("/data/officialRank/all").filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
        .or_else(|| val.pointer("/data/officialRank/select").filter(|v| v.as_object().is_some_and(|m| !m.is_empty())))
        .ok_or_else(|| IntegrationError::Decode("EasyScholar 缺少 officialRank 字段".into()))?;
    let rank = JournalRankSnapshot {
        abbr: str_fields(official, &["abbr"]),
        jcr: str_fields(official, &["sci", "jcr"]),
        cas: str_fields(official, &["sciUp", "sciBase", "cas"]),
        cas_top: str_fields(official, &["sciUpTop", "cas_top", "casTop"]),
        xr: str_fields(official, &["xr", "ccf"]),
        xr_top: str_fields(official, &["xrTop", "xr_top"]),
        beihe: str_fields(official, &["pku", "pku_core", "beihe"]),
        imf: official.get("sciif").or_else(|| official.get("imf")).and_then(as_f64_loose),
        jci: official.get("jci").and_then(as_f64_loose),
        updated_at: Some(now_ms),
    };
    if !has_journal_rank_data(&rank) {
        return Err(IntegrationError::Decode("未找到该期刊的分区信息".into()));
    }
    Ok(rank)
}

/// 按候选键顺序读取首个非空字符串字段。
fn str_fields(val: &Value, keys: &[&str]) -> String {
    keys.iter().find_map(|key| {
        val.get(*key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
    }).unwrap_or("").to_owned()
}

/// 兼容数字或数字字符串解析为 `f64`。
fn as_f64_loose(val: &Value) -> Option<f64> {
    val.as_f64().or_else(|| val.as_str().and_then(|s| s.trim().parse().ok()))
}

/// 对查询参数执行 RFC 3986 百分号编码。
fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 校验 SciGreat 真实嵌套 data 结构和蛇形字段解析。
    #[test]
    fn parses_nested_scigreat_and_easyscholar_rank_fields() {
        let sg = r#"{"results":[{"data":{"abbr":"TCST","jcr":"Q1","cas":"1区","cas_top":"是","xr":"A","xr_top":"是","pku":"北大核心","imf":"5.4","jci":1.8}}]}"#;
        let rank = parse_scigreat_rank(sg, 42).unwrap();
        assert_eq!((rank.abbr.as_str(), rank.jcr.as_str(), rank.cas.as_str(), rank.cas_top.as_str()), ("TCST", "Q1", "1区", "是"));
        assert_eq!((rank.xr.as_str(), rank.xr_top.as_str(), rank.beihe.as_str(), rank.imf), ("A", "是", "北大核心", Some(5.4)));
        let es = r#"{"code":200,"data":{"officialRank":{"all":{"sci":"Q1","sciBase":"2区","xr":"A","xrTop":"Top","pku":"北核","sciif":"4.2"}}}}"#;
        let rank = parse_easyscholar_rank(es, 99).unwrap();
        assert_eq!((rank.jcr.as_str(), rank.cas.as_str(), rank.xr.as_str(), rank.xr_top.as_str(), rank.beihe.as_str()), ("Q1", "2区", "A", "Top", "北核"));
        assert!(parse_scigreat_rank(r#"{"results":[{"data":{}}]}"#, 42).is_err());
    }
}
