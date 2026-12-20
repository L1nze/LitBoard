//! 流式模型调用执行器：整合安全 URL 校验、轮次固定、有限重试、取消中止与 SSE 累加。

use crate::budget::{RetryPolicy, TurnPin, TurnPinStore, estimate_tokens};
use crate::convert::{ChatMessage, ChatRequest, TokenUsage, convert_request_body};
use crate::error::AgentError;
use crate::protocol::{ApiDialect, HeaderInput, build_headers, detect_dialect, endpoint_for};
use crate::sse::{FinishOutcome, StreamAccumulator, StreamEvent};
use litboard_net::{
    CancelToken, Clock, HttpClient, HttpRequest, NetError, UrlPolicy, parse_retry_after_secs,
    validate_url,
};
use std::sync::Arc;

/// 服务商连接配置。
#[derive(Debug, Clone)]
pub struct ProviderConfig {
    /// 端点基础 URL（须为 HTTPS 或本机 localhost HTTP）。
    pub base_url: String,
    /// 服务商 API Key。
    pub api_key: String,
    /// 可选显式指定的接口协议形态。
    pub explicit_dialect: Option<ApiDialect>,
    /// 客户端 User-Agent。
    pub user_agent: String,
}

/// 单次流式模型调用的最终产出。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamRunResult {
    /// 累积的助手消息（即便中途取消或截断也保留已生成内容）。
    pub message: ChatMessage,
    /// 令牌消耗（优先上游实测，缺失时按字符估算）。
    pub usage: TokenUsage,
    /// 实际使用的协议形态。
    pub dialect: ApiDialect,
    /// 结束原因。
    pub finish_reason: String,
    /// 是否因用户取消提前终止。
    pub aborted: bool,
    /// 是否发生异常 EOF 或长度截断。
    pub partial: bool,
    /// 若发生截断或部分错误，附带可读说明。
    pub error_text: Option<String>,
    /// 流式过程中收集的增量事件。
    pub events: Vec<StreamEvent>,
}

/// 驱动多协议 SSE 对话请求的执行器。
pub struct AgentStreamRunner<C> {
    client: C,
    clock: Arc<dyn Clock>,
    retry: RetryPolicy,
    pins: TurnPinStore,
}

impl<C: HttpClient> AgentStreamRunner<C> {
    /// 创建带可注入 HTTP 客户端、时钟和重试策略的执行器。
    pub fn new(client: C, clock: Arc<dyn Clock>, retry: RetryPolicy) -> Self {
        Self { client, clock, retry, pins: TurnPinStore::new(50) }
    }

    /// 发起一次带轮次固定、有限退避和取消感知的流式模型请求。
    pub fn run_stream(
        &mut self,
        session_id: &str,
        turn_id: &str,
        provider: &ProviderConfig,
        request: &ChatRequest,
        cancel: &CancelToken,
    ) -> Result<StreamRunResult, AgentError> {
        cancel.check()?;
        let pin = self.resolve_turn_pin(session_id, turn_id, provider, &request.model)?;
        let http_req = build_stream_http_request(&pin, session_id, &provider.user_agent, request)?;
        let stream = self.fetch_stream_with_retry(&http_req, cancel)?;
        consume_sse_stream(pin.dialect, request, &stream.lines, cancel)
    }

    /// 校验端点 URL 与密钥并按 `(session_id, turn_id)` 固定本轮配置。
    fn resolve_turn_pin(
        &mut self,
        session_id: &str,
        turn_id: &str,
        provider: &ProviderConfig,
        model: &str,
    ) -> Result<TurnPin, AgentError> {
        if provider.api_key.trim().is_empty() {
            return Err(AgentError::Network(NetError::MissingKey));
        }
        let parsed = validate_url(&provider.base_url, UrlPolicy::HttpsOrLocalhost)?;
        let dialect = detect_dialect(&parsed.raw, provider.explicit_dialect, model);
        let candidate = TurnPin {
            base_url: parsed.raw.trim_end_matches('/').to_string(),
            api_key: provider.api_key.clone(),
            dialect,
        };
        if turn_id.is_empty() {
            Ok(candidate)
        } else {
            Ok(self.pins.get_or_pin(session_id, turn_id, candidate))
        }
    }

    /// 仅在尚未收到任何正文前对 429/502/503/504 与连接异常做有限退避重试。
    fn fetch_stream_with_retry(
        &self,
        req: &HttpRequest,
        cancel: &CancelToken,
    ) -> Result<litboard_net::SseStream, AgentError> {
        let mut attempt = 0usize;
        loop {
            cancel.check()?;
            match self.client.send_stream(req, cancel) {
                Ok(stream) if (200..300).contains(&stream.status) => return Ok(stream),
                Ok(stream) => {
                    let retry_after = parse_retry_after_secs(&stream.headers);
                    let retryable = matches!(stream.status, 429 | 502 | 503 | 504);
                    let err = NetError::HttpStatus {
                        status: stream.status,
                        retry_after_secs: retry_after,
                        body_snippet: stream.lines.join("\n").chars().take(300).collect(),
                    };
                    if !retryable || attempt >= self.retry.max_retries || retry_after.unwrap_or(0) > self.retry.max_retry_after_secs {
                        return Err(AgentError::Network(err));
                    }
                    let delay = compute_retry_delay(self.retry.base_delay_ms, attempt, retry_after);
                    attempt += 1;
                    self.clock.sleep_ms(delay, cancel)?;
                }
                Err(err) => {
                    if !err.is_retryable()
                        || attempt >= self.retry.max_retries
                        || err.retry_after_secs().unwrap_or(0) > self.retry.max_retry_after_secs
                    {
                        return Err(err.into());
                    }
                    let delay = compute_retry_delay(self.retry.base_delay_ms, attempt, err.retry_after_secs());
                    attempt += 1;
                    self.clock.sleep_ms(delay, cancel)?;
                }
            }
        }
    }
}

/// 组装目标协议的流式 POST 请求。
pub(crate) fn build_stream_http_request(
    pin: &TurnPin,
    session_id: &str,
    user_agent: &str,
    request: &ChatRequest,
) -> Result<HttpRequest, AgentError> {
    let url = endpoint_for(&pin.base_url, pin.dialect);
    let body_json = serde_json::to_string(&convert_request_body(request, pin.dialect))?;
    let mut req = HttpRequest::post_json(url, body_json);
    req.headers = build_headers(&HeaderInput {
        dialect: pin.dialect,
        api_key: &pin.api_key,
        base_url: &pin.base_url,
        session_id: &format!("litboard-{session_id}"),
        user_agent,
    });
    Ok(req)
}

/// 逐行消费 SSE 流并在中途取消时保留已生成内容。
fn consume_sse_stream(
    dialect: ApiDialect,
    request: &ChatRequest,
    lines: &[String],
    cancel: &CancelToken,
) -> Result<StreamRunResult, AgentError> {
    let mut acc = StreamAccumulator::new(dialect);
    let mut all_events = Vec::new();
    for line in lines {
        if cancel.is_cancelled() {
            let msg = acc.snapshot_message();
            let usage = estimate_fallback_usage(request, &msg);
            return Ok(StreamRunResult {
                message: msg,
                usage,
                dialect,
                finish_reason: String::new(),
                aborted: true,
                partial: false,
                error_text: None,
                events: all_events,
            });
        }
        let step_events = acc.push_line(line)?;
        all_events.extend(step_events);
    }
    match acc.finish() {
        FinishOutcome::Complete { message, usage, finish_reason } => {
            let usage = usage.unwrap_or_else(|| estimate_fallback_usage(request, &message));
            Ok(StreamRunResult {
                message,
                usage,
                dialect,
                finish_reason,
                aborted: false,
                partial: false,
                error_text: None,
                events: all_events,
            })
        }
        FinishOutcome::Incomplete { reason, message, usage, finish_reason } => {
            let usage = usage.unwrap_or_else(|| estimate_fallback_usage(request, &message));
            Ok(StreamRunResult {
                message,
                usage,
                dialect,
                finish_reason,
                aborted: false,
                partial: true,
                error_text: Some(reason),
                events: all_events,
            })
        }
    }
}

/// 计算指数退避与 Retry-After 中的较大值。
pub(crate) fn compute_retry_delay(base_ms: u64, attempt: usize, retry_after_secs: Option<u64>) -> u64 {
    let exp = base_ms.saturating_mul(1u64 << attempt.min(6));
    let header_ms = retry_after_secs.unwrap_or(0).saturating_mul(1000);
    exp.max(header_ms)
}

/// 当上游未提供真实 usage 时按文本粗估输入输出 token。
pub(crate) fn estimate_fallback_usage(req: &ChatRequest, msg: &ChatMessage) -> TokenUsage {
    let prompt: u64 = req.messages.iter().map(|m| estimate_tokens(&m.content)).sum();
    let completion = estimate_tokens(&msg.content);
    TokenUsage { prompt_tokens: prompt, completion_tokens: completion, estimated: true }
}
