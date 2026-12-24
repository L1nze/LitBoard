//! 流式多轮 Agent 运行时事件枚举、运行配置、轮次结果 DTO 与步骤收敛辅助函数。

use crate::budget::{RequestBudget, RetryPolicy};
use crate::convert::{ChatMessage, ChatRequest, TokenUsage, ToolDefinition};
use crate::error::AgentError;
use crate::permissions::{ApprovalLedger, PermissionMode};
use crate::plan::ResearchPlan;
use crate::protocol::ApiDialect;
use crate::runner::{ProviderConfig, estimate_fallback_usage};
use crate::runtime::DomainReceipt;
use crate::sse::{FinishOutcome, StreamAccumulator, StreamEvent};
use crate::tools::ToolExecutionContext;
use litboard_net::CancelToken;
use litboard_protocol::CommandEnvelope;
use litboard_research::CitationGraph;

/// 流式 Agent 运行时向宿主/UI 发出的实时增量与控制事件。
#[derive(Debug, Clone, PartialEq)]
pub enum AgentRunEvent {
    /// 助手正文流式增量。
    TextDelta(String),
    /// 模型推理思考过程流式增量。
    ReasoningDelta(String),
    /// 本地工具开始调用。
    ToolCallStarted {
        /// 工具调用 ID。
        id: String,
        /// 工具名。
        name: String,
        /// 原始 JSON 参数文本。
        args: String,
    },
    /// 本地工具调用完成。
    ToolCallFinished {
        /// 工具调用 ID。
        id: String,
        /// 工具名。
        name: String,
        /// 执行结果简短摘要。
        summary: String,
    },
    /// 写入类工具已获放行并产出标准化领域命令，交由应用组合根提交。
    DomainCommandEmitted {
        /// 工具调用 ID。
        id: String,
        /// 工具名。
        tool: String,
        /// 领域命令信封。
        command: CommandEnvelope,
        /// 摘要说明。
        summary: String,
        /// 本次是否经过用户明确批准。
        approved: bool,
        /// 主线程提交后填写的实际结果。
        receipt: DomainReceipt,
    },
    /// 敏感/写入工具等待用户审批。
    ApprovalRequired {
        /// 待审批工具调用 ID。
        id: String,
        /// 工具名。
        tool: String,
        /// 修改前后片段。
        diff: Vec<String>,
        /// 供用户确认的摘要信息。
        summary: String,
        /// 本次工具调用的解析参数，供宿主解析真实审批目标。
        args: serde_json::Value,
    },
    /// Token 消耗统计更新。
    UsageUpdate {
        /// 输入提示词 token 数。
        prompt_tokens: u64,
        /// 输出补全 token 数。
        completion_tokens: u64,
        /// 总计 token 数。
        total_tokens: u64,
    },
    /// 调研任务计划已更新（附带经证据链校验后的计划快照）。
    PlanUpdated(ResearchPlan),
    /// 引文网络图已构建完成（直接推送给纯 Rust 引文图画布渲染）。
    CitationGraphBuilt(CitationGraph),
    /// 本轮多步执行正常结束。
    Finished,
    /// 执行因网络、协议、预算或截断失败。
    Failed(String),
    /// 执行被用户取消令牌中止。
    Cancelled,
}

/// 单轮多步运行时配置。
#[derive(Debug, Clone)]
pub struct AgentRuntimeConfig {
    /// 宿主会话 ID。
    pub session_id: String,
    /// 宿主轮次 ID。
    pub turn_id: String,
    /// 服务商端点与凭据配置。
    pub provider: ProviderConfig,
    /// 目标模型名。
    pub model: String,
    /// 可选推理强度（`low` / `medium` / `high`）。
    pub reasoning_effort: Option<String>,
    /// 权限档位。
    pub permission_mode: PermissionMode,
    /// 步数与防卡死预算护栏。
    pub budget: RequestBudget,
    /// 暂态网络错误重试策略。
    pub retry: RetryPolicy,
    /// 系统提示词（若非空则自动前置）。
    pub system_prompt: String,
}

/// 单轮多步运行完成后的结构化产出。
#[derive(Debug, Clone)]
pub struct AgentTurnOutcome {
    /// 本轮追加的完整消息序列（含助手回复、工具调用与工具结果）。
    pub generated_messages: Vec<ChatMessage>,
    /// 本轮累计令牌消耗。
    pub usage: TokenUsage,
    /// 是否被用户取消。
    pub aborted: bool,
    /// 是否发生 EOF 或长度截断。
    pub partial: bool,
    /// 若发生截断或错误，附带可读说明。
    pub error_text: Option<String>,
}

/// 单步模型流式输出收敛结构。
pub(crate) struct StepResult {
    pub(crate) message: ChatMessage,
    pub(crate) usage: TokenUsage,
    pub(crate) aborted: bool,
    pub(crate) partial: bool,
    pub(crate) error_text: Option<String>,
}

/// 返回协议形态的简短展示名。
pub fn dialect_display_name(dialect: ApiDialect) -> &'static str {
    match dialect {
        ApiDialect::Chat => "Chat",
        ApiDialect::Responses => "Responses",
        ApiDialect::Messages => "Anthropic",
    }
}

/// 收尾单步或进入工具回执循环。
pub(crate) fn finish_or_continue_step(
    step: StepResult,
    working: &mut Vec<ChatMessage>,
    generated: &mut Vec<ChatMessage>,
    total_usage: &mut TokenUsage,
    on_event: &mut dyn FnMut(AgentRunEvent),
) -> Option<AgentTurnOutcome> {
    accumulate_usage(total_usage, &step.usage, on_event);
    if !step.message.content.is_empty() || step.message.reasoning.is_some() || !step.message.tool_calls.is_empty() {
        working.push(step.message.clone());
        generated.push(step.message.clone());
    }
    if step.aborted {
        on_event(AgentRunEvent::Cancelled);
        return Some(aborted_outcome(generated.clone(), total_usage.clone()));
    }
    if step.partial && !step.message.tool_calls.iter().any(|call| {
        crate::convert::parse_tool_arguments(&call.function.arguments).is_err()
    }) {
        let reason = step.error_text.unwrap_or_else(|| "流式输出被截断".into());
        on_event(AgentRunEvent::Failed(reason.clone()));
        return Some(AgentTurnOutcome { generated_messages: generated.clone(), usage: total_usage.clone(), aborted: false, partial: true, error_text: Some(reason) });
    }
    if step.message.tool_calls.is_empty() {
        on_event(AgentRunEvent::Finished);
        return Some(AgentTurnOutcome { generated_messages: generated.clone(), usage: total_usage.clone(), aborted: false, partial: false, error_text: None });
    }
    None
}

/// 处理工具批次中的取消或预算失败事件。
pub(crate) fn handle_tool_loop_error(
    err: AgentError,
    generated: Vec<ChatMessage>,
    usage: TokenUsage,
    on_event: &mut dyn FnMut(AgentRunEvent),
) -> Result<AgentTurnOutcome, AgentError> {
    if matches!(err, AgentError::Cancelled) {
        on_event(AgentRunEvent::Cancelled);
        return Ok(aborted_outcome(generated, usage));
    }
    on_event(AgentRunEvent::Failed(err.to_string()));
    Err(err)
}

/// 转发 SSE 文本与推理增量到运行时事件回调。
pub(crate) fn emit_stream_deltas(events: Vec<StreamEvent>, on_event: &mut dyn FnMut(AgentRunEvent)) {
    for ev in events {
        match ev {
            StreamEvent::Delta(t) => on_event(AgentRunEvent::TextDelta(t)),
            StreamEvent::ReasoningDelta(r) => on_event(AgentRunEvent::ReasoningDelta(r)),
            StreamEvent::ToolCallStart(_) | StreamEvent::Closed => {}
        }
    }
}

/// 组装工具执行上下文。
pub(crate) fn make_tool_ctx<'a>(
    cfg: &'a AgentRuntimeConfig,
    call_id: &'a str,
    approvals: &'a mut ApprovalLedger,
    cancel: &'a CancelToken,
) -> ToolExecutionContext<'a> {
    ToolExecutionContext {
        session_id: &cfg.session_id, turn_id: &cfg.turn_id, call_id,
        permission_mode: cfg.permission_mode, approvals, cancel,
    }
}

/// 从累加器提取本步消息、用量与截断状态。
pub(crate) fn finalize_step(acc: &StreamAccumulator, req: &ChatRequest, aborted: bool) -> StepResult {
    if aborted {
        let message = acc.snapshot_message();
        return StepResult { usage: estimate_fallback_usage(req, &message), message, aborted: true, partial: false, error_text: None };
    }
    match acc.finish() {
        FinishOutcome::Complete { message, usage, .. } => StepResult {
            usage: usage.unwrap_or_else(|| estimate_fallback_usage(req, &message)),
            message, aborted: false, partial: false, error_text: None,
        },
        FinishOutcome::Incomplete { reason, message, usage, .. } => StepResult {
            usage: usage.unwrap_or_else(|| estimate_fallback_usage(req, &message)),
            message, aborted: false, partial: true, error_text: Some(reason),
        },
    }
}

/// 汇集模型历史，剥离工具的临时图片。
pub(crate) fn build_initial_messages(system_prompt: &str, history: &[ChatMessage]) -> Vec<ChatMessage> {
    let mut out = Vec::new();
    if !system_prompt.trim().is_empty() {
        out.push(ChatMessage { role: "system".into(), content: system_prompt.trim().into(), ..ChatMessage::default() });
    }
    out.extend(history.iter().filter(|m| m.role != "error").map(|m| {
        if m.role == "tool" { m.transcript_copy() } else { m.clone() }
    }));
    out
}

/// 构造请求并按模型能力公开视觉工具。
pub(crate) fn build_chat_request(cfg: &AgentRuntimeConfig, msgs: &[ChatMessage], tools: &[ToolDefinition]) -> ChatRequest {
    let vision = crate::protocol::supports_vision(&cfg.model);
    let tools = tools.iter().filter(|tool| vision || !matches!(tool.name.as_str(), "render_pdf_pages" | "render_session_pdf_pages"))
        .cloned().collect();
    let messages = msgs.iter().map(|msg| if vision { msg.clone() } else { msg.transcript_copy() }).collect();
    ChatRequest {
        model: cfg.model.clone(), messages, tools,
        max_tokens: Some(cfg.budget.max_output_tokens), reasoning_effort: cfg.reasoning_effort.clone(),
        stream: true, replay_reasoning: false,
    }
}

/// 累计令牌消耗并推送 `UsageUpdate` 事件。
pub(crate) fn accumulate_usage(total: &mut TokenUsage, step: &TokenUsage, on_event: &mut dyn FnMut(AgentRunEvent)) {
    total.prompt_tokens += step.prompt_tokens;
    total.completion_tokens += step.completion_tokens;
    total.estimated = total.estimated || step.estimated;
    on_event(AgentRunEvent::UsageUpdate {
        prompt_tokens: total.prompt_tokens, completion_tokens: total.completion_tokens,
        total_tokens: total.prompt_tokens + total.completion_tokens,
    });
}

/// 构造被用户取消时的返回结构。
pub(crate) fn aborted_outcome(generated_messages: Vec<ChatMessage>, usage: TokenUsage) -> AgentTurnOutcome {
    AgentTurnOutcome { generated_messages, usage, aborted: true, partial: false, error_text: None }
}

/// 按字符上限截断单个工具结果。
pub(crate) fn truncate_tool_output(text: &str, cap: usize) -> String {
    if text.chars().count() <= cap {
        return text.to_string();
    }
    let head: String = text.chars().take(cap).collect();
    format!("{head}\n…[工具结果已截断]")
}

/// 截取审批摘要用的简短参数预览。
pub(crate) fn short_args(raw: &str) -> String {
    let mut preview = raw.split_whitespace().flat_map(|word| word.chars().chain([' ']));
    let mut s: String = preview.by_ref().take(80).collect();
    if s.ends_with(' ') { s.pop(); }
    if preview.next().is_some_and(|c| c != ' ') || preview.next().is_some() {
        s.push('…');
    }
    s
}
