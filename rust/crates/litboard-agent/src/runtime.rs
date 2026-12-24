//! 真实多轮 Agent 流式运行时：三协议实时 SSE 消费、工具闭环、权限审批、预算/卡死护栏与取消中断。

#[path = "runtime_receipt.rs"]
mod receipt;
#[path = "runtime_tools.rs"]
mod runtime_tools;
#[path = "runtime_limits.rs"]
mod runtime_limits;
use runtime_limits::{context_overflow, limit_error, output_limit, trim_request};
pub use receipt::DomainReceipt;

pub use crate::runtime_types::{
    AgentRunEvent, AgentRuntimeConfig, AgentTurnOutcome, dialect_display_name,
};

use crate::budget::{TurnPin, TurnPinStore};
use crate::convert::{ChatMessage, ChatRequest, TokenUsage, ToolDefinition};
use crate::error::AgentError;
use crate::permissions::{ApprovalLedger, PermissionMode};
use crate::plan::{SharedPlanState, SharedTranscriptSlot, tool_alias_map};
use crate::protocol::detect_dialect;
use crate::research_tools::SharedGraphSlot;
use crate::runner::{build_stream_http_request, compute_retry_delay};
use crate::runtime_types::{
    StepResult, aborted_outcome, build_chat_request, build_initial_messages, emit_stream_deltas,
    finalize_step, finish_or_continue_step, handle_tool_loop_error,
};
use crate::sse::StreamAccumulator;
use crate::tools::ToolRegistry;
use litboard_net::{CancelToken, Clock, HttpClient, HttpRequest, NetError, UrlPolicy, validate_url};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// 审批等待回调别名：接收 `(call_id, tool, summary, cancel)`，返回是否批准。
pub type ApprovalWaiter<'a> =
    &'a mut dyn FnMut(&str, &str, &str, &CancelToken) -> Result<bool, AgentError>;

/// 单轮运行所需的宿主工具集合（注册表、Schema 清单及可选调研状态槽）。
pub struct AgentToolSet<'a> {
    /// 本地与调研工具注册表。
    pub registry: &'a ToolRegistry,
    /// 工具 JSON Schema 定义列表。
    pub definitions: &'a [ToolDefinition],
    /// 可选调研计划共享槽（用于自动派发 `PlanUpdated` 事件）。
    pub plan_slot: Option<SharedPlanState>,
    /// 可选实时对话历史槽（供 `update_research_plan` 校验 `[cN]` 证据链）。
    pub transcript_slot: Option<SharedTranscriptSlot>,
    /// 可选引文图共享槽（用于自动派发 `CitationGraphBuilt` 事件）。
    pub graph_slot: Option<SharedGraphSlot>,
}

impl<'a> AgentToolSet<'a> {
    /// 以仅包含注册表与定义清单的最小形态构造工具集合。
    pub fn simple(registry: &'a ToolRegistry, definitions: &'a [ToolDefinition]) -> Self {
        Self { registry, definitions, plan_slot: None, transcript_slot: None, graph_slot: None }
    }
}

/// 驱动真实 HTTPS/SSE 多轮对话与本地工具执行闭环的核心运行时。
pub struct AgentRuntime<C> {
    client: C,
    clock: Arc<dyn Clock>,
    pins: TurnPinStore,
    approvals: ApprovalLedger,
    live_permission: Option<Arc<Mutex<PermissionMode>>>,
    historical_retry: bool,
}

impl<C: HttpClient> AgentRuntime<C> {
    /// 创建多轮流式 Agent 运行时实例。
    pub fn new(client: C, clock: Arc<dyn Clock>) -> Self {
        Self { client, clock, pins: TurnPinStore::new(50), approvals: ApprovalLedger::default(), live_permission: None, historical_retry: false }
    }

    /// 禁止历史重试执行写入工具。
    pub fn set_historical_retry(&mut self, enabled: bool) {
        self.historical_retry = enabled;
    }

    /// 绑定宿主在生成中可更新的权限档位。
    pub fn set_live_permission(&mut self, mode: Arc<Mutex<PermissionMode>>) {
        self.live_permission = Some(mode);
    }

    /// 未绑定实时档位的调用方继续使用轮配置。
    fn current_permission(&self, fallback: PermissionMode) -> PermissionMode {
        self.live_permission.as_ref().map_or(fallback, |mode| {
            *mode.lock().unwrap_or_else(|err| err.into_inner())
        })
    }

    /// 运行完整一轮模型与工具闭环。
    pub fn run_turn(
        &mut self, cfg: &AgentRuntimeConfig, history: &[ChatMessage], tools: AgentToolSet<'_>,
        cancel: &CancelToken, on_event: &mut dyn FnMut(AgentRunEvent), wait_approval: ApprovalWaiter<'_>,
    ) -> Result<AgentTurnOutcome, AgentError> {
        let pin = self.resolve_pin(cfg)?;
        let mut cfg = cfg.clone();
        let mut tool_budget = cfg.budget.clone();
        tool_budget.reset_turn();
        let mut working = build_initial_messages(&cfg.system_prompt, history);
        let (mut generated, mut usage) = (Vec::new(), TokenUsage::default());
        loop {
            if cancel.is_cancelled() {
                on_event(AgentRunEvent::Cancelled);
                return Ok(aborted_outcome(generated, usage));
            }
            let (mut step, aliases) = self.run_model_step(&pin, &mut cfg, &working, tools.definitions, cancel, on_event)?;
            step.message.turn_id = Some(cfg.turn_id.clone());
            if let Some(done) = finish_or_continue_step(step, &mut working, &mut generated, &mut usage, on_event) {
                return Ok(done);
            }
            let calls = working.last().map(|m| m.tool_calls.clone()).unwrap_or_default();
            if let Err(err) = self.execute_tool_batch(&cfg, &calls, &tools, &aliases, &mut tool_budget, cancel, &mut working, &mut generated, on_event, wait_approval) {
                return handle_tool_loop_error(err, generated, usage, on_event);
            }
        }
    }

    /// 按实际请求窗口编号并处理服务商限额。
    fn run_model_step(
        &self, pin: &TurnPin, cfg: &mut AgentRuntimeConfig, working: &[ChatMessage],
        tool_defs: &[ToolDefinition], cancel: &CancelToken, on_event: &mut dyn FnMut(AgentRunEvent),
    ) -> Result<(StepResult, HashMap<String, String>), AgentError> {
        let (mut retried_output, mut retried_context) = (false, false);
        loop {
            let window = trim_request(working, tool_defs, &cfg.budget);
            let req = build_chat_request(cfg, &window, tool_defs);
            match self.stream_one_step(pin, cfg, &req, cancel, on_event) {
                Ok(step) => return Ok((step, tool_alias_map(&req.messages).1)),
                Err(AgentError::Cancelled) => return Ok((finalize_step(&StreamAccumulator::new(pin.dialect), &req, true), HashMap::new())),
                Err(err) => {
                    if adjust_limits(cfg, &err, &mut retried_output, &mut retried_context) { continue; }
                    on_event(AgentRunEvent::Failed(err.to_string()));
                    return Err(err);
                }
            }
        }
    }

    /// 校验端点 URL 与 API Key 并按 `(session_id, turn_id)` 固定本轮连接配置。
    fn resolve_pin(&mut self, cfg: &AgentRuntimeConfig) -> Result<TurnPin, AgentError> {
        let parsed = validate_url(&cfg.provider.base_url, UrlPolicy::HttpsOrLocalhost)?;
        let is_local = litboard_net::url::is_localhost_name(&parsed.host);
        if cfg.provider.api_key.trim().is_empty() && !is_local {
            return Err(AgentError::Network(NetError::MissingKey));
        }
        let dialect = detect_dialect(&parsed.raw, cfg.provider.explicit_dialect, &cfg.model);
        let pin = TurnPin {
            base_url: parsed.raw.trim_end_matches('/').to_string(),
            api_key: cfg.provider.api_key.clone(),
            dialect,
        };
        Ok(if cfg.turn_id.is_empty() { pin } else { self.pins.get_or_pin(&cfg.session_id, &cfg.turn_id, pin) })
    }

    /// 取消后收尾，已输出内容的步骤不重试。
    fn stream_one_step(
        &self, pin: &TurnPin, cfg: &AgentRuntimeConfig, req: &ChatRequest, cancel: &CancelToken,
        on_event: &mut dyn FnMut(AgentRunEvent),
    ) -> Result<StepResult, AgentError> {
        let http_req = build_stream_http_request(pin, &cfg.session_id, &cfg.provider.user_agent, req)?;
        let mut attempt = 0usize;
        loop {
            cancel.check()?;
            let mut acc = StreamAccumulator::new(pin.dialect);
            match self.drive_sse_once(&http_req, &mut acc, cancel, on_event) {
                Ok(()) => return Ok(finalize_step(&acc, req, false)),
                Err(AgentError::Cancelled) => return Ok(finalize_step(&acc, req, true)),
                Err(err) if acc.has_emitted_content() => {
                    let mut partial = finalize_step(&acc, req, false);
                    partial.partial = true;
                    partial.error_text = Some(err.to_string());
                    return Ok(partial);
                }
                Err(AgentError::Network(err)) if retryable(cfg, &err, attempt) => {
                    let delay = compute_retry_delay(cfg.retry.base_delay_ms, attempt, err.retry_after_secs());
                    attempt += 1;
                    self.clock.sleep_ms(delay, cancel)?;
                }
                Err(err) => return Err(err),
            }
        }
    }

    /// 调用 `HttpClient::send_stream_lines` 实时推送增量至累加器与事件回调。
    fn drive_sse_once(
        &self,
        http_req: &HttpRequest,
        acc: &mut StreamAccumulator,
        cancel: &CancelToken,
        on_event: &mut dyn FnMut(AgentRunEvent),
    ) -> Result<(), AgentError> {
        let mut upstream_err: Option<AgentError> = None;
        let res = self.client.send_stream_lines(http_req, cancel, &mut |line| match acc.push_line(line) {
            Ok(events) => { emit_stream_deltas(events, on_event); Ok(()) }
            Err(err) => { upstream_err = Some(err); Err(NetError::Transport("upstream_sse_error".into())) }
        });
        if let Some(err) = upstream_err {
            return Err(err);
        }
        let meta = res?;
        if !(200..300).contains(&meta.status) {
            return Err(AgentError::Network(NetError::HttpStatus {
                status: meta.status, retry_after_secs: litboard_net::parse_retry_after_secs(&meta.headers),
                body_snippet: String::new(),
            }));
        }
        Ok(())
    }
}

/// 检查暂态错误的重试次数与等待上限。
fn retryable(cfg: &AgentRuntimeConfig, err: &NetError, attempt: usize) -> bool {
    err.is_retryable() && attempt < cfg.retry.max_retries
        && err.retry_after_secs().unwrap_or(0) <= cfg.retry.max_retry_after_secs
}

/// 每种明确限制在同一步只降额一次。
fn adjust_limits(cfg: &mut AgentRuntimeConfig, err: &AgentError, output: &mut bool, context: &mut bool) -> bool {
    let Some(text) = limit_error(err) else { return false };
    if !*output && let Some(limit) = output_limit(text).filter(|&limit| limit > 0 && limit < cfg.budget.max_output_tokens) {
        cfg.budget.max_output_tokens = limit;
        *output = true;
        return true;
    }
    let smaller = (cfg.budget.context_tokens / 2).max(8000);
    if !*context && context_overflow(text) && smaller < cfg.budget.context_tokens {
        cfg.budget.context_tokens = smaller;
        *context = true;
        return true;
    }
    false
}
