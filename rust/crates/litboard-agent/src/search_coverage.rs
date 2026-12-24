//! 按来源记录检索范围、返回、持久化和预算内展示的条数。

use super::work_detail::clip;
use litboard_research::{DiscoveryReport, discovery_live::SourceFetchStatus};
use serde_json::{Value, json};

/// 用实际回读的最终身份计算单源保存条数。
pub(super) fn routes(report: &DiscoveryReport) -> Vec<Value> {
    report.statuses.iter().map(|status| {
        let stored = report.candidates.iter().filter(|row| row.found_in.contains(&status.source)).count();
        route(status, stored)
    }).collect()
}

/// 未知值使用空值，避免把上游失败算作零命中。
fn route(status: &SourceFetchStatus, stored: usize) -> Value {
    let ok = status.error.is_none();
    let chinese = litboard_research::chinese_page::supports(status.source) || status.source == litboard_research::DiscoverySource::PubScholar;
    let state = if chinese { status.outcome() } else if ok { "ok" } else { "failed" };
    let mut coverage = json!(status.coverage);
    coverage["fetched"] = json!(ok.then_some(status.count));
    let mut out = json!({ "source":status.source.as_str(),"ok":ok,"status":state,
        "count":status.coverage.upstream_total,"coverage":coverage,"stored":ok.then_some(stored),
        "returned":ok.then_some(status.count),"shown":ok.then_some(0),"omitted":ok.then_some(stored),
        "truncated":truncated(status.coverage.exhausted, ok.then_some(stored)) });
    if let Some(error) = &status.error { out["error"] = json!(safe_error(error)); }
    if let Some(url) = &status.browser_url {
        if url.len() <= 800 {
            out["browserUrl"] = json!(url);
            out["browserContinuation"] = json!(true);
        }
        out["note"] = if litboard_research::chinese_page::supports(status.source) {
            json!("在文献发现选择同一来源和检索词，打开官网人工验证后继续导入公开题录，再查本地调研库")
        } else { json!("可在浏览器人工继续检索") };
    }
    out
}

/// 截断错误正文，保留源名和失败类别信息。
pub(super) fn safe_error(raw: &str) -> String { raw.chars().filter(|c| !c.is_control()).take(200).collect() }

/// 覆盖未知时不宣称扫描完整。
fn truncated(exhausted: Option<bool>, omitted: Option<usize>) -> Option<bool> {
    if omitted.is_some_and(|n| n > 0) { Some(true) } else { exhausted.map(|value| !value) }
}

/// 以实际出现在回执中的命中更新各源展示统计。
pub(super) fn mark_shown(routes: &mut [Value], works: &[Value]) {
    for route in routes {
        let Some(stored) = route["stored"].as_u64() else { continue; };
        let shown = works.iter().filter(|work| work["foundIn"].as_array().is_some_and(|providers| providers.contains(&route["source"]))).count();
        let omitted = (stored as usize).saturating_sub(shown);
        route["shown"] = json!(shown);
        route["omitted"] = json!(omitted);
        route["truncated"] = json!(truncated(route["coverage"]["exhausted"].as_bool(), Some(omitted)));
    }
}

/// 超长回执保留完整链接或返回空值。
pub(super) fn link(raw: &str) -> &str {
    if raw.len() > 800 || raw.chars().any(char::is_control) { "" } else { raw }
}

/// 缩短可展示诊断，避免上游输出挤掉检索结果。
pub(super) fn quality(mut quality: litboard_research::quality::RankReport) -> Value {
    quality.warnings.truncate(4);
    for item in &mut quality.warnings { *item = clip(item, 140); }
    json!(quality)
}
