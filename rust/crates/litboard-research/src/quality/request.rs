//! 固定渠道请求的限速、429 退避及脱敏错误分类。

use super::Provider;
use litboard_net::{
    CancelToken, Clock, HostThrottle, HttpClient, HttpRequest, HttpResponse, NetError,
    parse_retry_after_secs,
};
use serde_json::Value;

const TIMEOUT_MS: u64 = 20_000;
const RETRIES: usize = 2;

pub(in crate::quality) struct RequestContext<'a> {
    pub client: &'a dyn HttpClient,
    pub cancel: &'a CancelToken,
    pub clock: &'a dyn Clock,
    pub throttle: &'a HostThrottle,
}

#[derive(Debug)]
pub(in crate::quality) enum Failure {
    Cancelled,
    Rejected(&'static str),
}
enum AttemptError {
    Failed(Failure),
    Retry(u64),
}

/// 请求错误仅输出固定描述，不透传 URL、响应体或底层错误文本。
pub(super) fn request_json(
    provider: Provider,
    mut request: HttpRequest,
    ctx: &RequestContext<'_>,
) -> Result<Value, Failure> {
    request.timeout_ms = TIMEOUT_MS;
    request
        .headers
        .insert("Accept".into(), "application/json".into());
    for attempt in 0..=RETRIES {
        match request_attempt(provider, &request, ctx) {
            Ok(payload) => return Ok(payload),
            Err(AttemptError::Failed(error)) => return Err(error),
            Err(AttemptError::Retry(hint)) if attempt < RETRIES && hint <= 15_000 => {
                ctx.clock
                    .sleep_ms(hint.max(1200 * (1u64 << attempt)), ctx.cancel)
                    .map_err(net_failure)?;
            }
            Err(AttemptError::Retry(_)) => {
                return Err(Failure::Rejected("请求过于频繁或配额冷却中（429）"));
            }
        }
    }
    unreachable!()
}

/// 每次重试独立获取限速许可，发送后先检查取消。
fn request_attempt(
    provider: Provider,
    request: &HttpRequest,
    ctx: &RequestContext<'_>,
) -> Result<Value, AttemptError> {
    ctx.cancel.check().map_err(|_| AttemptError::Failed(Failure::Cancelled))?;
    let response = {
        let _permit = ctx
            .throttle
            .acquire(provider.host(), ctx.clock, ctx.cancel)
            .map_err(|error| AttemptError::Failed(net_failure(error)))?;
        ctx.client.send(request, ctx.cancel)
    };
    ctx.cancel.check().map_err(|_| AttemptError::Failed(Failure::Cancelled))?;
    classify(response)
}

/// 分类期刊接口响应或网络故障并确定重试状态。
fn classify(response: Result<HttpResponse, NetError>) -> Result<Value, AttemptError> {
    match response {
        Ok(response) => classify_response(response),
        Err(NetError::HttpStatus {
            status,
            retry_after_secs,
            body_snippet,
        }) => {
            status_check(
                status,
                0,
                body_snippet.contains("daily_limit_exceeded"),
                retry_after_secs,
            )?;
            Err(rejected("HTTP 响应失败"))
        }
        Err(error) => Err(AttemptError::Failed(net_failure(error))),
    }
}

/// 检查评级响应大小、JSON 及业务状态。
fn classify_response(response: HttpResponse) -> Result<Value, AttemptError> {
    if response.body.len() > 4 * 1024 * 1024 {
        return Err(rejected("响应过大"));
    }
    let payload: Result<Value, _> = serde_json::from_slice(&response.body);
    let code = payload
        .as_ref()
        .ok()
        .and_then(|p| api_code(&p["code"]))
        .unwrap_or(0);
    let daily = payload
        .as_ref()
        .ok()
        .is_some_and(|p| p["status"] == "daily_limit_exceeded");
    status_check(
        response.status,
        code,
        daily,
        parse_retry_after_secs(&response.headers),
    )?;
    payload.map_err(|_| rejected("响应 JSON 无效"))
}

/// 兼容数值或数字字符串形式的评级状态码。
fn api_code(value: &Value) -> Option<u16> {
    value
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
        .or_else(|| value.as_str()?.parse().ok())
}

/// 按 HTTP 和业务状态判定授权、配额及重试。
fn status_check(http: u16, code: u16, daily: bool, retry: Option<u64>) -> Result<(), AttemptError> {
    if matches!(http, 401 | 403) || matches!(code, 401 | 403) {
        return Err(rejected("密钥无效、过期或无权限（401/403）"));
    }
    if http == 402 || code == 402 || daily {
        return Err(rejected("API 配额已用完"));
    }
    if http == 429 || code == 429 {
        return Err(AttemptError::Retry(retry.unwrap_or(0).saturating_mul(1000)));
    }
    if !(200..300).contains(&http) || code != 200 {
        return Err(rejected("API 请求失败或响应状态无效"));
    }
    Ok(())
}

/// 构造不可重试的评级请求拒绝状态。
fn rejected(reason: &'static str) -> AttemptError {
    AttemptError::Failed(Failure::Rejected(reason))
}
/// 将评级网络故障转换为脱敏失败原因。
fn net_failure(error: NetError) -> Failure {
    match error {
        NetError::Cancelled => Failure::Cancelled,
        NetError::QuotaBlocked { .. } => Failure::Rejected("API 配额冷却中"),
        NetError::Timeout(_) => Failure::Rejected("期刊接口请求超时"),
        NetError::TooManyRedirects(_) => Failure::Rejected("期刊接口发生重定向"),
        _ => Failure::Rejected("期刊接口连接失败"),
    }
}
