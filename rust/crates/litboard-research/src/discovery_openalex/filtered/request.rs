//! OpenAlex 元数据请求不跟随重定向，错误只返回安全的固定说明。

use super::{CancelToken, LiveDiscoveryClient, ResearchError, ResearchWork, cancel_error};
use crate::{discovery::normalize_openalex_work, discovery_cn::encode_query};
use crate::discovery_live::{SourceCoverage, coverage::{FetchedSource, count}};
use serde_json::Value;

impl LiveDiscoveryClient {
    /// 编码检索参数并请求 OpenAlex 规范题录。
    pub(super) fn filtered_rows(
        &self,
        params: &[(&str, String)],
        cancel: &CancelToken,
    ) -> Result<FetchedSource, ResearchError> {
        let query = params
            .iter()
            .map(|(key, value)| format!("{key}={}", encode_query(value)))
            .collect::<Vec<_>>()
            .join("&");
        let payload =
            self.openalex_json(&format!("{}/works?{query}", self.openalex_base), cancel)?;
        let works = rows(&payload, cancel)?;
        let records = payload["results"].as_array().map_or(0,Vec::len);
        let coverage = SourceCoverage::page(records, count(&payload["meta"]["count"]), None);
        Ok(FetchedSource { works, coverage })
    }
}

/// 解析检索结果并拒绝无法识别的非空题录列表。
fn rows(payload: &Value, cancel: &CancelToken) -> Result<Vec<ResearchWork>, ResearchError> {
    let rows = payload
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| blocked("OpenAlex 缺少有效的结果列表"))?;
    let mut works = Vec::new();
    for row in rows {
        cancel.check().map_err(cancel_error)?;
        let mut work = normalize_openalex_work(row);
        if work.title.is_empty() {
            work.title = row
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .into();
        }
        if !work.id.is_empty() && !work.title.is_empty() {
            works.push(work);
        }
    }
    if !rows.is_empty() && works.is_empty() {
        return Err(blocked("OpenAlex 结果列表没有有效题录"));
    }
    Ok(works)
}

/// 构造 OpenAlex 元数据请求阻断错误。
fn blocked(message: &str) -> ResearchError {
    ResearchError::WebFetchBlocked(message.into())
}
