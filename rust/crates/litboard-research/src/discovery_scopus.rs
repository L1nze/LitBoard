//! Elsevier Scopus 授权检索，COMPLETE 优先并在授权限制时一次降级。

#[path = "discovery_scopus/record.rs"]
mod record;
use super::{
    CancelToken, LiveDiscoveryClient, ResearchError, ResearchWork, metadata::MetadataFailure,
};
use crate::discovery_cn::encode_query;
use super::{SourceCoverage, coverage::{FetchedSource, count}};
use serde_json::Value;

const OFFICIAL: &str = "https://api.elsevier.com";

impl LiveDiscoveryClient {
    /// 返回授权 Scopus 检索的标准题录。
    pub fn search_scopus(&self, query: &str, limit: usize, year_from: Option<i32>, year_to: Option<i32>,
        cancel: &CancelToken) -> Result<Vec<ResearchWork>, ResearchError> {
        self.search_scopus_page(query, limit, year_from, year_to, cancel).map(|page| page.works)
    }

    /// 保留 Scopus 授权视图的真实覆盖范围。
    pub(super) fn search_scopus_page(&self, query: &str, limit: usize, year_from: Option<i32>, year_to: Option<i32>,
        cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
        self.check_scopus_destination()?;
        let expr = expression(query, year_from, year_to)?;
        let limit = limit.clamp(1, 25);
        let base = self.scopus_base.trim_end_matches('/');
        let url = format!(
            "{base}/content/search/scopus?query={}&count={limit}",
            encode_query(&expr)
        );
        let result = match self.scopus_view(&url, "COMPLETE", cancel) {
            Err(MetadataFailure::Status(401 | 403)) => self.scopus_view(&url, "STANDARD", cancel),
            result => result,
        }
        .map_err(|err| err.for_service("Scopus"))?;
        scopus_rows(&result, limit, &self.scopus_api_key, cancel)
    }

    /// 校验 Scopus 授权密钥及允许的请求端点。
    fn check_scopus_destination(&self) -> Result<(), ResearchError> {
        if self.scopus_api_key.trim().is_empty() {
            return Err(ResearchError::InvalidInput(
                "尚未配置 Elsevier / Scopus API Key".into(),
            ));
        }
        let base = self.scopus_base.trim_end_matches('/');
        if base == OFFICIAL || self.scopus_explicit_key && is_test_loopback(base) {
            return Ok(());
        }
        Err(ResearchError::InvalidInput(
            "Scopus API Key 仅允许发送到官方 HTTPS 服务".into(),
        ))
    }

    /// 按指定视图发送受保护的 Scopus 请求。
    fn scopus_view(
        &self,
        url: &str,
        view: &str,
        cancel: &CancelToken,
    ) -> Result<Value, MetadataFailure> {
        self.metadata_json(
            &format!("{url}&view={view}"),
            &[("X-ELS-APIKey", &self.scopus_api_key)],
            cancel,
        )
    }
}

/// 只有成对显式注入的测试端点和测试密钥可使用回环。
fn is_test_loopback(base: &str) -> bool {
    if base.contains(['?', '#', '\\']) || base.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    litboard_net::validate_url(base, litboard_net::UrlPolicy::HttpsOrLocalhost)
        .ok()
        .is_some_and(|url| matches!(url.host.as_str(), "127.0.0.1" | "::1" | "localhost"))
}

/// 校验关键词和年份并构造 Scopus 主题检索式。
fn expression(query: &str, from: Option<i32>, to: Option<i32>) -> Result<String, ResearchError> {
    let query = query.trim();
    if query.is_empty() || query.len() > 4096 {
        return Err(ResearchError::InvalidInput(
            "Scopus 检索词不能为空且最多 4096 字节".into(),
        ));
    }
    if from
        .into_iter()
        .chain(to)
        .any(|year| !(1..=9999).contains(&year))
        || from.zip(to).is_some_and(|(a, b)| a > b)
    {
        return Err(ResearchError::InvalidInput(
            "Scopus 检索年份范围无效".into(),
        ));
    }
    let mut expr = format!("TITLE-ABS-KEY({query})");
    if let Some(y) = from {
        expr.push_str(&format!(" AND PUBYEAR > {}", y - 1));
    }
    if let Some(y) = to {
        expr.push_str(&format!(" AND PUBYEAR < {}", y + 1));
    }
    Ok(expr)
}

/// 规范化 Scopus 题录并清除含凭据链接。
fn scopus_rows(
    payload: &Value,
    limit: usize,
    key: &str,
    cancel: &CancelToken,
) -> Result<FetchedSource, ResearchError> {
    let rows = scopus_entries(payload)?;
    let coverage = SourceCoverage::page(rows.len(), payload.pointer("/search-results/opensearch:totalResults").and_then(count), None);
    let mut works = Vec::new();
    let encoded_key = encode_query(key.trim());
    for row in rows.iter().take(limit) {
        cancel
            .check()
            .map_err(|e| ResearchError::InvalidInput(e.to_string()))?;
        if let Some(mut work) = record::normalize(row) {
            if work.page_url.contains(key.trim()) || work.page_url.contains(&encoded_key) {
                work.page_url.clear();
            }
            works.push(work);
        }
    }
    if !rows.is_empty() && works.is_empty() {
        return Err(ResearchError::WebFetchBlocked(
            "Scopus 结果中没有有效题录".into(),
        ));
    }
    Ok(FetchedSource { works, coverage })
}

/// 提取 Scopus 结果列表并处理零命中。
fn scopus_entries(payload: &Value) -> Result<&[Value], ResearchError> {
    let zero = payload
        .pointer("/search-results/opensearch:totalResults")
        .is_some_and(|v| v.as_u64() == Some(0) || v.as_str() == Some("0"));
    if zero {
        return Ok(&[]);
    }
    payload
        .pointer("/search-results/entry")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| ResearchError::WebFetchBlocked("Scopus 缺少结果列表".into()))
}
