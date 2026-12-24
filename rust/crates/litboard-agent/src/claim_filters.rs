//! 逐论点检索的年份区间和期刊质量门槛。离线请求不触发外部评级查询。
use super::{AgentError, Row, Search, Value, json, parse_year};
use std::collections::BTreeMap;

type Years = (Option<i32>, Option<i32>);

/// 同时兼容原应用的起止年份及 LitMCP 年份表达式。
pub(super) fn years(args: &Value) -> Result<Years,AgentError> {
    let range = (parse_year(args,"yearFrom")?,parse_year(args,"yearTo")?);
    let Some(v) = args.get("publication_year").filter(|v| !v.is_null()) else { return Ok(range) };
    let raw = v.as_str().ok_or_else(year_error)?.trim();
    if raw.is_empty() { return Ok(range); }
    if range != (None,None) { return Err(AgentError::InvalidInput("年份只能使用一种写法".into())); }
    if let Some((left,right)) = raw.split_once('-') { return Ok((Some(year(left)?), Some(year(right)?))); }
    for op in [">=","<=",">","<","="] {
        let Some(tail) = raw.strip_prefix(op) else { continue };
        let n = year(tail)?;
        return match op {
            ">=" => Ok((Some(n),None)), "<=" => Ok((None,Some(n))),
            ">" if n<9999 => Ok((Some(n+1),None)), "<" if n>1 => Ok((None,Some(n-1))),
            "=" => Ok((Some(n),Some(n))), _ => Err(year_error()),
        };
    }
    let n = year(raw)?;
    Ok((Some(n),Some(n)))
}

/// 必须是完整四位年份。
fn year(value: &str) -> Result<i32,AgentError> {
    if value.len() != 4 || !value.bytes().all(|b|b.is_ascii_digit()) { return Err(year_error()); }
    value.parse().ok().filter(|n| *n>0).ok_or_else(year_error)
}

/// 提供可修改的参数示例。
fn year_error() -> AgentError { AgentError::InvalidInput("publication_year 应为 2024、2021-2024 或 >2021 等".into()) }

impl Search<'_> {
    /// 筛查本地候选，已用完预算时仅读本机有效缓存。
    pub(super) fn filter_local(&self, rows:&mut BTreeMap<String,Row>, online:bool,
        routes:&mut Vec<Value>) -> Result<(),AgentError> {
        let rule = self.screen.journal_rank.trim();
        if rule.is_empty() || rows.is_empty() { return Ok(()); }
        let mut works = rows.values().map(|r|r.work.clone()).collect();
        let report = self.client.screen_evidence(self.db,&mut works,rule,online,self.cancel);
        self.cancel.check()?;
        let r = report.map_err(|e| AgentError::UpstreamError(e.to_string()))?;
        routes.push(json!({"source":"journal_rank","scope":"local","kept":r.kept,
            "unknown":r.unknown,"unmatched":r.unmatched,"cacheOnly":!online}));
        rows.clear();
        for w in works { super::add(rows,w,&["local"]); }
        Ok(())
    }
}
