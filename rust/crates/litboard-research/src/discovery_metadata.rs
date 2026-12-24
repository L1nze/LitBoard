//! 受保护的学术元数据单跳请求及统一脱敏错误。

use super::{CancelToken, LiveDiscoveryClient, ResearchError, Value};
use crate::discovery_cn::{
    AutocompleteEntity, encode_query, get_json_with_headers, normalize_entity_kind,
    parse_autocomplete_item,
};
use litboard_net::{HttpRequest, NetError};

pub(super) const OPENALEX: &str = "https://api.openalex.org/";
const S2: &str = "https://api.semanticscholar.org/";

pub(super) enum MetadataFailure {
    Status(u16),
    Quota,
    Timeout,
    Cancelled,
    TooLarge,
    InvalidJson,
    Network,
}

impl From<NetError> for MetadataFailure {
    /// 将网络错误转换为元数据失败类别。
    fn from(error: NetError) -> Self {
        match error {
            NetError::HttpStatus { status, .. } => Self::Status(status),
            NetError::QuotaBlocked { .. } => Self::Quota,
            NetError::Timeout(_) => Self::Timeout,
            NetError::Cancelled => Self::Cancelled,
            NetError::BodyTooLarge { .. } => Self::TooLarge,
            _ => Self::Network,
        }
    }
}

impl MetadataFailure {
    /// 返回固定说明，不携带响应体、完整 URL、请求头或原始传输异常。
    pub(super) fn for_service(self, service: &str) -> ResearchError {
        let reason = match self {
            Self::Status(code) => format!("HTTP {code}：{}", status_reason(code)),
            Self::Quota => "配额冷却中，请稍后重试".into(),
            Self::Timeout => "请求超时，请稍后重试".into(),
            Self::Cancelled => return ResearchError::InvalidInput("请求已取消".into()),
            Self::TooLarge => "返回数据超过大小限制".into(),
            Self::InvalidJson => "返回无效 JSON".into(),
            Self::Network => "网络请求失败，请检查网络与访问设置".into(),
        };
        ResearchError::WebFetchBlocked(format!("{service} {reason}"))
    }
}

/// 按 HTTP 状态生成脱敏的检索失败原因。
fn status_reason(code: u16) -> &'static str {
    match code {
        400 => "查询或过滤条件不合法，请检查检索条件",
        401 | 403 => "鉴权失败，请检查 API Key 或访问权限",
        429 => "限流或配额不足，请稍后重试",
        300..=399 => "检索端点异常重定向",
        500..=599 => "上游服务暂时不可用，请稍后重试",
        _ => "上游拒绝请求，请检查检索条件",
    }
}

impl LiveDiscoveryClient {
    /// 调用 OpenAlex 实体补全，官方域使用受保护的 API Key。
    pub fn autocomplete_entity(
        &self,
        entity_type: &str,
        query: &str,
        limit: usize,
        cancel: &CancelToken,
    ) -> Result<Vec<AutocompleteEntity>, ResearchError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(ResearchError::InvalidInput("补全关键词不能为空".into()));
        }
        let kind = normalize_entity_kind(entity_type)?;
        let limit = limit.clamp(1, 20);
        let url = format!(
            "{}/autocomplete/{kind}?q={}&per-page={limit}",
            self.openalex_base,
            encode_query(query)
        );
        let json = self.openalex_json(&url, cancel)?;
        let rows = json
            .get("results")
            .and_then(Value::as_array)
            .ok_or_else(|| ResearchError::WebFetchBlocked("OpenAlex 补全缺少结果列表".into()))?;
        Ok(rows
            .iter()
            .filter_map(|item| parse_autocomplete_item(kind, item))
            .take(limit)
            .collect())
    }

    /// 既有检索入口仅向官方域附加对应密钥，授权请求采用受保护单跳。
    pub(super) fn get_json(
        &self,
        url: &str,
        use_s2_key: bool,
        cancel: &CancelToken,
    ) -> Result<Value, ResearchError> {
        if url.starts_with(OPENALEX) && !self.openalex_key.is_empty() {
            return self.openalex_json(url, cancel);
        }
        if use_s2_key && url.starts_with(S2) && !self.s2_api_key.trim().is_empty() {
            return self
                .metadata_json(url, &[("x-api-key", &self.s2_api_key)], cancel)
                .map_err(|err| err.for_service("Semantic Scholar"));
        }
        get_json_with_headers(self.http.as_ref(), url, &self.user_agent, &[], cancel)
    }

    /// 过滤检索、补全与原有签名请求共用官方域限制和单跳 JSON。
    pub(super) fn openalex_json(
        &self,
        url: &str,
        cancel: &CancelToken,
    ) -> Result<Value, ResearchError> {
        self.metadata_json(&self.openalex_signed_url(url), &[], cancel)
            .map_err(|err| err.for_service("OpenAlex"))
    }

    /// 区分精确查询的未命中与服务故障。
    pub(super) fn exact_json(&self, url: &str, source: &str, cancel: &CancelToken) -> Result<Option<Value>, ResearchError> {
        let signed = if source == "OpenAlex" { self.openalex_signed_url(url) } else { url.to_owned() };
        match self.metadata_json(&signed, &[], cancel) {
            Ok(json) => Ok(Some(json)),
            Err(MetadataFailure::Status(404)) => Ok(None),
            Err(error) => Err(error.for_service(source)),
        }
    }

    /// OpenAlex 密钥仅附加至官方学术端点。
    fn openalex_signed_url(&self, url: &str) -> String {
        if url.starts_with(OPENALEX) && !self.openalex_key.is_empty() {
            let separator = if url.contains('?') { '&' } else { '?' };
            format!("{url}{separator}api_key={}", encode_query(&self.openalex_key))
        } else { url.to_owned() }
    }

    /// 不跟随重定向，不输出不可信错误详情。
    pub(super) fn metadata_json(
        &self,
        url: &str,
        extra: &[(&str, &str)],
        cancel: &CancelToken,
    ) -> Result<Value, MetadataFailure> {
        cancel.check()?;
        let mut req = HttpRequest::get(url);
        req.headers
            .insert("User-Agent".into(), self.user_agent.clone());
        req.headers
            .insert("Accept".into(), "application/json".into());
        for &(key, value) in extra {
            if !value.trim().is_empty() {
                req.headers.insert(key.into(), value.trim().into());
            }
        }
        req.timeout_ms = 30_000;
        let response = self.http.send_once(&req, cancel)?;
        cancel.check()?;
        if response.status != 200 {
            return Err(MetadataFailure::Status(response.status));
        }
        serde_json::from_slice(&response.body).map_err(|_| MetadataFailure::InvalidJson)
    }
}
