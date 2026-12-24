//! 工具调用、实时权限及领域提交回执。
use super::{AgentRuntime, AgentToolSet, ApprovalWaiter, DomainReceipt};
use crate::budget::RequestBudget;
use crate::convert::{ChatMessage, MessageMedia, ToolCall, parse_tool_arguments};
use crate::error::AgentError;
use crate::permissions::ApprovalGrant;
use crate::plan::{SharedTranscriptSlot, bind_request_evidence};
use crate::runtime_types::{AgentRunEvent, AgentRuntimeConfig, make_tool_ctx, short_args, truncate_tool_output};
use crate::protocol::supports_vision;
use crate::tools::{MAX_TOOL_IMAGE_BYTES, MAX_TOOL_IMAGES, ReadView, ToolExecution, ToolOutcome, ToolRegistry};
use litboard_net::{CancelToken, HttpClient};
use serde_json::{Value, json};
use std::collections::HashMap;

impl<C: HttpClient> AgentRuntime<C> {
    /// 按序执行工具，并将已完成的实际结果交给检查点。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn execute_tool_batch(
        &mut self, cfg: &AgentRuntimeConfig, calls: &[ToolCall], tools: &AgentToolSet<'_>,
        aliases: &HashMap<String, String>, budget: &mut RequestBudget, cancel: &CancelToken, working: &mut Vec<ChatMessage>,
        generated: &mut Vec<ChatMessage>, on_event: &mut dyn FnMut(AgentRunEvent),
        wait_approval: ApprovalWaiter<'_>,
    ) -> Result<(), AgentError> {
        for msg in working.iter_mut().filter(|m| m.role == "tool") { msg.media.clear(); }
        let mut images = BatchImages { bytes: MAX_TOOL_IMAGE_BYTES, slots: MAX_TOOL_IMAGES };
        for call in calls {
            cancel.check()?;
            let arguments = bind_tool_arguments(call, aliases);
            let bound = arguments.is_ok();
            record_tool_step(budget, call, bound)?;
            sync_transcript_slot(&tools.transcript_slot, working);
            emit_tool_start(call, bound, on_event);
            let view = images.view(cfg, budget, working);
            let reply = match arguments {
                Ok(args) => self.run_single_tool(cfg, call, &args, tools.registry, cancel, &view, on_event, wait_approval)?,
                Err(error) => failed_result(&error.to_string(), false),
            };
            images.consume(&reply.media);
            let summary = reply.append(call, &cfg.turn_id, budget.tool_output_cap, working, generated);
            sync_transcript_slot(&tools.transcript_slot, working);
            on_event(AgentRunEvent::ToolCallFinished { id: call.id.clone(), name: call.function.name.clone(), summary });
            if bound { emit_post_tool_state(&call.function.name, tools, on_event); }
        }
        Ok(())
    }

    /// 执行前读取当前权限，审批重试也使用最新档位。
    #[allow(clippy::too_many_arguments)]
    fn run_single_tool(
        &mut self, cfg: &AgentRuntimeConfig, call: &ToolCall, raw_args: &Value, registry: &ToolRegistry,
        cancel: &CancelToken, view: &ReadView<'_>, on_event: &mut dyn FnMut(AgentRunEvent), wait_approval: ApprovalWaiter<'_>,
    ) -> Result<ToolReply, AgentError> {
        if self.historical_retry && !safe_during_retry(registry, &call.function.name, raw_args) {
            return Ok(failed_result("历史回复重试仅执行只读操作。如需写入，请另行发起请求。", false));
        }
        let first = self.execute_with_current_permission(cfg, call, raw_args, registry, cancel, view);
        let (outcome, approved) = match first {
            Ok(ok) => (ok, false),
            Err(AgentError::ApprovalRequired { tool, reason }) => {
                match self.resolve_approval_and_retry(cfg, call, &tool, &reason, raw_args, registry, cancel, view, on_event, wait_approval) {
                    Ok(Some(ok)) => (ok, true),
                    Ok(None) => return Ok(failed_result("用户拒绝了该操作", true)),
                    Err(AgentError::Cancelled) => return Err(AgentError::Cancelled),
                    Err(err) => return Ok(failed_result(&err.to_string(), false)),
                }
            }
            Err(AgentError::Cancelled) => return Err(AgentError::Cancelled),
            Err(err) => return Ok(failed_result(&err.to_string(), false)),
        };
        Ok(project_tool_outcome(call, outcome, approved, on_event))
    }

    /// 不使用轮开始时过期的权限副本。
    #[allow(clippy::too_many_arguments)]
    fn execute_with_current_permission(
        &mut self, cfg: &AgentRuntimeConfig, call: &ToolCall, args: &Value,
        registry: &ToolRegistry, cancel: &CancelToken, view: &ReadView<'_>,
    ) -> Result<ToolExecution, AgentError> {
        let mode = self.current_permission(cfg.permission_mode);
        let mut ctx = make_tool_ctx(cfg, &call.id, &mut self.approvals, cancel);
        ctx.permission_mode = mode;
        registry.execute_for_model(&call.function.name, args, &mut ctx, view)
    }

    /// 审批通过后签发单次调用授权，再按当前档位执行。
    #[allow(clippy::too_many_arguments)]
    fn resolve_approval_and_retry(
        &mut self, cfg: &AgentRuntimeConfig, call: &ToolCall, tool: &str, reason: &str,
        raw_args: &Value, registry: &ToolRegistry, cancel: &CancelToken, view: &ReadView<'_>,
        on_event: &mut dyn FnMut(AgentRunEvent), wait_approval: ApprovalWaiter<'_>,
    ) -> Result<Option<ToolExecution>, AgentError> {
        let summary = format!("{tool}（{reason}）：{}", short_args(&call.function.arguments));
        let diff = if tool == "edit_file" { crate::file_tools::preview(raw_args) } else { Vec::new() };
        on_event(AgentRunEvent::ApprovalRequired { diff, id: call.id.clone(), tool: tool.to_string(), summary: summary.clone(), args: raw_args.clone() });
        if !wait_approval(&call.id, tool, &summary, cancel)? { return Ok(None); }
        cancel.check()?;
        self.approvals.grant(ApprovalGrant {
            session_id: cfg.session_id.clone(), turn_id: cfg.turn_id.clone(),
            call_id: call.id.clone(), tool_name: tool.to_string(),
        });
        let outcome = self.execute_with_current_permission(cfg, call, raw_args, registry, cancel, view);
        // 若当前档位已放行，也吊销本次未消费的批准，防止重放。
        self.approvals.consume(&cfg.session_id, &cfg.turn_id, &call.id, tool);
        outcome.map(Some)
    }
}

/// 校验参数并绑定本次请求的证据编号。
fn bind_tool_arguments(call: &ToolCall, aliases: &HashMap<String, String>) -> Result<Value, AgentError> {
    let mut args = parse_tool_arguments(&call.function.arguments)?;
    if call.function.name == "update_research_plan" { bind_request_evidence(&mut args, aliases)?; }
    Ok(args)
}

/// 记录拒绝步数和有效调用的重复签名。
fn record_tool_step(budget: &mut RequestBudget, call: &ToolCall, bound: bool) -> Result<(), AgentError> {
    if !bound { return budget.count_step(); }
    budget.record_step(&call.function.name, &call.function.arguments)?;
    if budget.is_stuck() {
        return Err(AgentError::BudgetExceeded(format!("检测到重复工具调用卡死：{}", call.function.name)));
    }
    Ok(())
}

/// 发出调用状态并隐藏被拒参数。
fn emit_tool_start(call: &ToolCall, bound: bool, on_event: &mut dyn FnMut(AgentRunEvent)) {
    let args = if bound { call.function.arguments.clone() } else { String::new() };
    on_event(AgentRunEvent::ToolCallStarted { id: call.id.clone(), name: call.function.name.clone(), args });
}

/// 拒绝重试期间可能写库或保存文件的工具。
fn safe_during_retry(registry: &ToolRegistry, name: &str, args: &Value) -> bool {
    !registry.spec_of(name).is_some_and(|spec| spec.policy.is_write || spec.policy.is_network)
        && args["fetch_fulltext"] != true
        && !matches!(name, "render_pdf_pages" | "render_session_pdf_pages")
}

struct BatchImages { bytes: usize, slots: usize }

impl BatchImages {
    /// 提供剩余图像额度并预留短证据编号。
    fn view<'a>(&self, cfg: &AgentRuntimeConfig, budget: &RequestBudget, transcript: &'a [ChatMessage]) -> ReadView<'a> {
        ReadView { transcript, text_cap: budget.tool_output_cap.saturating_sub(32),
            image_bytes: self.bytes, image_slots: self.slots, vision: supports_vision(&cfg.model) }
    }

    /// 累计同批图片数量及编码前大小。
    fn consume(&mut self, media: &[MessageMedia]) {
        self.slots = self.slots.saturating_sub(media.len());
        self.bytes = self.bytes.saturating_sub(media.iter().map(|m| m.data_base64.len() / 4 * 3).sum());
    }
}

struct ToolReply {
    content: String,
    summary: String,
    media: Vec<MessageMedia>,
    structured: bool,
}

impl ToolReply {
    /// 将图片只加入模型请求，回执供检查点使用。
    fn append(mut self, call: &ToolCall, turn: &str, cap: usize, working: &mut Vec<ChatMessage>, generated: &mut Vec<ChatMessage>) -> String {
        let content = if !self.structured { truncate_tool_output(&self.content, cap) }
            else if self.content.chars().count() <= cap { self.content }
            else { self.media.clear(); r#"{"ok":false}"#.into() };
        let mut msg = ChatMessage { role: "tool".into(), content, tool_call_id: Some(call.id.clone()),
            name: Some(call.function.name.clone()), turn_id: Some(turn.into()), ..Default::default() };
        generated.push(msg.clone());
        msg.media = self.media;
        working.push(msg);
        self.summary
    }
}

/// 标记不能作为成功证据的工具结果。
fn failed_result(error: &str, denied: bool) -> ToolReply {
    ToolReply { content: json!({ "ok": false, "denied": denied, "error": error }).to_string(),
        summary: format!("失败：{error}"), media: Vec::new(), structured: true }
}

/// 合并工具回执和临时媒体。
fn project_tool_outcome(call: &ToolCall, execution: ToolExecution, approved: bool, on_event: &mut dyn FnMut(AgentRunEvent)) -> ToolReply {
    let ToolExecution { outcome, media, structured } = execution;
    let (content, summary) = match outcome {
        ToolOutcome::ReadOnly(val) if call.function.name == "edit_file" => {
            let summary = val["summary"].as_str().unwrap_or("已保存本地文件").to_owned();
            (val.to_string(), summary)
        }
        ToolOutcome::ReadOnly(val) => (val.to_string(), "已返回查询结果".into()),
        ToolOutcome::DomainCommand { command, summary } => match project_domain_outcome(call, command, summary, approved, on_event) {
            Ok(reply) => reply,
            Err(error) => return failed_result(&error, false),
        },
    };
    ToolReply { content, summary, media, structured }
}

/// 领域命令必须由宿主返回真实执行结果。
fn project_domain_outcome(call: &ToolCall, command: litboard_protocol::CommandEnvelope, summary: String, approved: bool,
    on_event: &mut dyn FnMut(AgentRunEvent)) -> Result<(String, String), String> {
    let receipt = DomainReceipt::default();
    on_event(AgentRunEvent::DomainCommandEmitted {
        id: call.id.clone(), tool: call.function.name.clone(), command, summary, approved, receipt: receipt.clone(),
    });
    let value = receipt.take()?;
    let summary = value.get("summary").and_then(Value::as_str).unwrap_or("宿主已返回结果").to_owned();
    Ok((value.to_string(), summary))
}

/// 同步工作消息，供证据链校验及检查点读取。
fn sync_transcript_slot(slot: &Option<SharedTranscriptSlot>, working: &[ChatMessage]) {
    if let Some(s) = slot { *s.lock().unwrap_or_else(|e| e.into_inner()) = working.iter().map(ChatMessage::transcript_copy).collect(); }
}

/// 工具完成后推送调研计划与图谱状态。
fn emit_post_tool_state(tool_name: &str, tools: &AgentToolSet<'_>, on_event: &mut dyn FnMut(AgentRunEvent)) {
    if tool_name == "update_research_plan" && let Some(slot) = &tools.plan_slot && let Some(plan) = slot.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        on_event(AgentRunEvent::PlanUpdated(plan));
    }
    if tool_name == "build_graph" && let Some(slot) = &tools.graph_slot && let Some(graph) = slot.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        on_event(AgentRunEvent::CitationGraphBuilt(graph));
    }
}
