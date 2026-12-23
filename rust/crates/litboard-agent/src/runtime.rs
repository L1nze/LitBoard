//! 真实多轮 Agent 流式运行时：三协议实时 SSE 消费、工具闭环、权限审批、预算/卡死护栏与取消中断。

pub use crate::runtime_types::{
    AgentRunEvent, AgentRuntimeConfig, AgentTurnOutcome, dialect_display_name,
};

use crate::budget::{RequestBudget, TurnPin, TurnPinStore};
use crate::convert::{ChatMessage, ChatRequest, TokenUsage, ToolCall, ToolDefinition};
use crate::error::AgentError;
use crate::permissions::{ApprovalGrant, ApprovalLedger};
use crate::plan::{SharedPlanState, SharedTranscriptSlot};
use crate::protocol::detect_dialect;
use crate::research_tools::SharedGraphSlot;
use crate::runner::{build_stream_http_request, compute_retry_delay};
use crate::runtime_types::{
    StepResult, aborted_outcome, build_chat_request, build_initial_messages, emit_stream_deltas,
    finalize_step, finish_or_continue_step, handle_tool_loop_error, make_tool_ctx, short_args,
    truncate_tool_output,
};
use crate::sse::StreamAccumulator;
use crate::tools::{ToolOutcome, ToolRegistry};
use litboard_net::{CancelToken, Clock, HttpClient, HttpRequest, NetError, UrlPolicy, validate_url};
use serde_json::{Value, json};
use std::sync::Arc;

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
}

impl<C: HttpClient> AgentRuntime<C> {
    /// 创建多轮流式 Agent 运行时实例。
    pub fn new(client: C, clock: Arc<dyn Clock>) -> Self {
        Self { client, clock, pins: TurnPinStore::new(50), approvals: ApprovalLedger::default() }
    }

    /// 运行完整一轮多步流式对话（模型流式输出 -> 工具执行/审批 -> 继续生成直至收尾）。
    pub fn run_turn(
        &mut self,
        cfg: &AgentRuntimeConfig,
        history: &[ChatMessage],
        tools: AgentToolSet<'_>,
        cancel: &CancelToken,
        on_event: &mut dyn FnMut(AgentRunEvent),
        wait_approval: ApprovalWaiter<'_>,
    ) -> Result<AgentTurnOutcome, AgentError> {
        let pin = self.resolve_pin(cfg)?;
        let mut budget = cfg.budget.clone();
        budget.reset_turn();
        let mut working = build_initial_messages(&cfg.system_prompt, history, budget.history_message_cap());
        let (mut generated, mut usage) = (Vec::new(), TokenUsage::default());
        loop {
            if cancel.is_cancelled() {
                on_event(AgentRunEvent::Cancelled);
                return Ok(aborted_outcome(generated, usage));
            }
            let step = self.run_model_step(&pin, cfg, &working, tools.definitions, cancel, on_event)?;
            if let Some(done) = finish_or_continue_step(step, &mut working, &mut generated, &mut usage, on_event) {
                return Ok(done);
            }
            let calls = working.last().map(|m| m.tool_calls.clone()).unwrap_or_default();
            if let Err(err) = self.execute_tool_batch(cfg, &calls, &tools, &mut budget, cancel, &mut working, &mut generated, on_event, wait_approval) {
                return handle_tool_loop_error(err, generated, usage, on_event);
            }
        }
    }

    /// 构造请求并驱动单步模型流式输出，失败时统一发出 `Failed` 事件。
    fn run_model_step(
        &self,
        pin: &TurnPin,
        cfg: &AgentRuntimeConfig,
        working: &[ChatMessage],
        tool_defs: &[ToolDefinition],
        cancel: &CancelToken,
        on_event: &mut dyn FnMut(AgentRunEvent),
    ) -> Result<StepResult, AgentError> {
        let req = build_chat_request(cfg, working, tool_defs);
        match self.stream_one_step(pin, cfg, &req, cancel, on_event) {
            Ok(step) => Ok(step),
            Err(AgentError::Cancelled) => Ok(finalize_step(&StreamAccumulator::new(pin.dialect), &req, true)),
            Err(err) => {
                on_event(AgentRunEvent::Failed(err.to_string()));
                Err(err)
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

    /// 流式请求单步模型回复：仅在未吐出任何内容前对暂态网络/429/5xx 做有限重试。
    fn stream_one_step(
        &self,
        pin: &TurnPin,
        cfg: &AgentRuntimeConfig,
        req: &ChatRequest,
        cancel: &CancelToken,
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
                Err(AgentError::Network(err))
                    if !acc.has_emitted_content()
                        && err.is_retryable()
                        && attempt < cfg.retry.max_retries
                        && err.retry_after_secs().unwrap_or(0) <= cfg.retry.max_retry_after_secs =>
                {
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

    /// 逐个执行本步工具调用（含预算/卡死检测、交互审批与计划/引文图事件回传）。
    #[allow(clippy::too_many_arguments)]
    fn execute_tool_batch(
        &mut self,
        cfg: &AgentRuntimeConfig,
        calls: &[ToolCall],
        tools: &AgentToolSet<'_>,
        budget: &mut RequestBudget,
        cancel: &CancelToken,
        working: &mut Vec<ChatMessage>,
        generated: &mut Vec<ChatMessage>,
        on_event: &mut dyn FnMut(AgentRunEvent),
        wait_approval: ApprovalWaiter<'_>,
    ) -> Result<(), AgentError> {
        for call in calls {
            cancel.check()?;
            budget.record_step(&call.function.name, &call.function.arguments)?;
            if budget.is_stuck() {
                return Err(AgentError::BudgetExceeded(format!("检测到重复工具调用卡死：{}", call.function.name)));
            }
            sync_transcript_slot(&tools.transcript_slot, working);
            on_event(AgentRunEvent::ToolCallStarted { id: call.id.clone(), name: call.function.name.clone(), args: call.function.arguments.clone() });
            let (content, summary) = self.run_single_tool(cfg, call, tools.registry, cancel, on_event, wait_approval)?;
            on_event(AgentRunEvent::ToolCallFinished { id: call.id.clone(), name: call.function.name.clone(), summary });
            emit_post_tool_state(&call.function.name, tools, on_event);
            let msg = ChatMessage {
                role: "tool".into(), content: truncate_tool_output(&content, budget.tool_output_cap),
                tool_call_id: Some(call.id.clone()), name: Some(call.function.name.clone()), ..Default::default()
            };
            working.push(msg.clone());
            generated.push(msg);
        }
        Ok(())
    }

    /// 执行单个工具调用并在触发审批时等待宿主决策。
    fn run_single_tool(&mut self, cfg: &AgentRuntimeConfig, call: &ToolCall, registry: &ToolRegistry, cancel: &CancelToken, on_event: &mut dyn FnMut(AgentRunEvent), wait_approval: ApprovalWaiter<'_>) -> Result<(String, String), AgentError> {
        let raw_args: Value = serde_json::from_str(&call.function.arguments).unwrap_or_else(|_| json!({}));
        let first = {
            let mut ctx = make_tool_ctx(cfg, &call.id, &mut self.approvals, cancel);
            registry.execute(&call.function.name, &raw_args, &mut ctx)
        };
        let outcome = match first {
            Ok(ok) => ok,
            Err(AgentError::ApprovalRequired { tool, reason }) => {
                match self.resolve_approval_and_retry(cfg, call, &tool, &reason, &raw_args, registry, cancel, on_event, wait_approval)? {
                    Some(ok) => ok,
                    None => return Ok((json!({ "ok": false, "denied": true, "reason": "用户拒绝了该操作" }).to_string(), "已拒绝".into())),
                }
            }
            Err(err) => return Ok((json!({ "ok": false, "error": err.to_string() }).to_string(), format!("失败：{err}"))),
        };
        Ok(project_tool_outcome(call, outcome, on_event))
    }

    /// 审批后重试工具调用。
    #[allow(clippy::too_many_arguments)]
    fn resolve_approval_and_retry(&mut self, cfg: &AgentRuntimeConfig, call: &ToolCall, tool: &str, reason: &str, raw_args: &Value, registry: &ToolRegistry, cancel: &CancelToken, on_event: &mut dyn FnMut(AgentRunEvent), wait_approval: ApprovalWaiter<'_>) -> Result<Option<ToolOutcome>, AgentError> {
        let summary = format!("{tool}（{reason}）：{}", short_args(&call.function.arguments));
        let diff = if tool == "edit_file" { crate::file_tools::preview(raw_args) } else { Vec::new() };
        on_event(AgentRunEvent::ApprovalRequired { diff, id: call.id.clone(), tool: tool.to_string(), summary: summary.clone() });
        if !wait_approval(&call.id, tool, &summary, cancel)? {
            return Ok(None);
        }
        self.approvals.grant(ApprovalGrant {
            session_id: cfg.session_id.clone(), turn_id: cfg.turn_id.clone(),
            call_id: call.id.clone(), tool_name: tool.to_string(),
        });
        let mut ctx = make_tool_ctx(cfg, &call.id, &mut self.approvals, cancel);
        registry.execute(&call.function.name, raw_args, &mut ctx).map(Some)
    }
}

/// 回传工具结果并分发领域命令。
fn project_tool_outcome(call: &ToolCall, outcome: ToolOutcome, on_event: &mut dyn FnMut(AgentRunEvent)) -> (String, String) {
    match outcome {
        ToolOutcome::ReadOnly(val) if call.function.name == "edit_file" => {
            (val.to_string(), "已保存本地文件".into())
        }
        ToolOutcome::ReadOnly(val) => (val.to_string(), "已返回查询结果".into()),
        ToolOutcome::DomainCommand { command, summary } => {
            on_event(AgentRunEvent::DomainCommandEmitted { id: call.id.clone(), tool: call.function.name.clone(), command, summary: summary.clone() });
            (json!({ "ok": true, "dispatched": true, "summary": summary }).to_string(), summary)
        }
    }
}

/// 同步当前工作消息序列至实时快照槽，供 `update_research_plan` 核验 `[cN]` 证据链。
fn sync_transcript_slot(slot: &Option<SharedTranscriptSlot>, working: &[ChatMessage]) {
    if let Some(s) = slot { *s.lock().unwrap_or_else(|e| e.into_inner()) = working.to_vec(); }
}

/// 工具完成后自动将更新后的调研计划或新建引文图推送给宿主 UI。
fn emit_post_tool_state(tool_name: &str, tools: &AgentToolSet<'_>, on_event: &mut dyn FnMut(AgentRunEvent)) {
    if tool_name == "update_research_plan" && let Some(slot) = &tools.plan_slot && let Some(plan) = slot.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        on_event(AgentRunEvent::PlanUpdated(plan));
    }
    if tool_name == "build_graph" && let Some(slot) = &tools.graph_slot && let Some(graph) = slot.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        on_event(AgentRunEvent::CitationGraphBuilt(graph));
    }
}
