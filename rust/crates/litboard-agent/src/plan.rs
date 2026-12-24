//! 校验调研计划的依赖、工具调用与会话附件。

#[path = "plan_archive.rs"]
mod archive;
#[path = "plan_artifacts.rs"]
mod artifacts;
#[path = "plan_evidence.rs"]
mod evidence;

use crate::{AgentError, ChatMessage, SessionStore, ToolRegistry};
use artifacts::Artifacts;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub use archive::PlanArchive;
pub use artifacts::artifact_label;
pub use evidence::{is_successful_tool_result, tool_alias_map, valid_evidence_ids};
pub(crate) use evidence::bind_request_evidence;

/// 调研步骤状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStepStatus {
    /// 待执行。
    Pending,
    /// 进行中。
    InProgress,
    /// 已完成并有可核验依据。
    Completed,
    /// 受阻或依据待核验。
    Blocked,
}

/// 带可核验完成依据的调研步骤。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanStep {
    /// 会话内步骤标识。
    pub id: String,
    /// 步骤内容。
    pub content: String,
    /// 当前状态。
    pub status: PlanStepStatus,
    /// 供界面显示的短编号。
    #[serde(default)]
    pub evidence_ids: Vec<String>,
    /// 与原始调用配对的稳定身份。
    #[serde(default)]
    pub evidence_call_ids: Vec<String>,
    /// 前置步骤标识。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// 已登记的会话产物。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    /// 状态备注。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// 会话级调研任务计划。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchPlan {
    /// 调研目标。
    pub goal: String,
    /// 有序步骤。
    pub steps: Vec<PlanStep>,
}

/// 运行中共享的计划和对话快照。
pub type SharedPlanState = Arc<Mutex<Option<ResearchPlan>>>;
/// 当前会话实际工具历史。
pub type SharedTranscriptSlot = Arc<Mutex<Vec<ChatMessage>>>;

/// 校验无需会话附件的计划更新。
pub fn validate_plan_update(raw: &Value, messages: &[ChatMessage]) -> Result<ResearchPlan, AgentError> {
    let mut plan = shape(raw)?;
    verify(&mut plan, messages, None, Check::Aliases)?;
    Ok(plan)
}

/// 限制计划大小并核验依赖图。
fn shape(raw: &Value) -> Result<ResearchPlan, AgentError> {
    let goal = raw["goal"].as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= 300)
        .ok_or_else(|| invalid("计划 goal 需为 1–300 字非空文本"))?;
    let items = raw["steps"].as_array().filter(|s| !s.is_empty() && s.len() <= 12)
        .ok_or_else(|| invalid("steps 需包含 1–12 个步骤"))?;
    let steps = items.iter().enumerate().map(parse_step).collect::<Result<Vec<_>, _>>()?;
    verify_graph(&steps)?;
    Ok(ResearchPlan { goal: goal.to_owned(), steps })
}

/// 解析单个步骤的状态与引用。
fn parse_step((index, item): (usize, &Value)) -> Result<PlanStep, AgentError> {
    let fallback = format!("step-{}", index + 1);
    let id = item["id"].as_str().unwrap_or(&fallback).trim();
    if id.is_empty() || id.chars().count() > 64 || id.chars().any(char::is_whitespace) {
        return Err(invalid("步骤 id 需为 1–64 个非空白字符"));
    }
    let content = item["content"].as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= 180)
        .ok_or_else(|| invalid("步骤 content 需为 1–180 字"))?;
    let status = match item.get("status") {
        None => PlanStepStatus::Pending,
        Some(value) => serde_json::from_value(value.clone()).map_err(|_| invalid("无效步骤状态"))?,
    };
    let note = item["note"].as_str().unwrap_or("").trim().chars().take(300).collect();
    Ok(PlanStep { id: id.into(), content: content.into(), status, note,
        evidence_ids: if item.get("evidenceCallIds").is_none() { evidence::evidence_tokens(item)? } else { Vec::new() },
        evidence_call_ids: strings(item, "evidenceCallIds")?, depends_on: strings(item, "dependsOn")?,
        artifacts: strings(item, "artifacts")? })
}

/// 按顺序去重并限制引用长度。
fn strings(item: &Value, key: &str) -> Result<Vec<String>, AgentError> {
    let Some(raw) = item.get(key).filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let error = || invalid(format!("{key} 需为最多 30 项的非空字符串数组"));
    let values = raw.as_array().filter(|a| a.len() <= 30).ok_or_else(error)?;
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for value in values {
        let text = value.as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= 512).ok_or_else(error)?;
        if seen.insert(text) { items.push(text.to_owned()); }
    }
    Ok(items)
}

/// 拒绝重复步骤、未知依赖及依赖环。
fn verify_graph(steps: &[PlanStep]) -> Result<(), AgentError> {
    let ids: HashSet<_> = steps.iter().map(|s| &s.id).collect();
    if ids.len() != steps.len() { return Err(invalid("步骤 id 重复")); }
    if steps.iter().filter(|s| s.status == PlanStepStatus::InProgress).count() > 1 {
        return Err(invalid("同一时刻只允许一个进行中步骤"));
    }
    if steps.iter().flat_map(|s| &s.depends_on).any(|id| !ids.contains(id)) {
        return Err(invalid("计划包含未知依赖"));
    }
    let mut visited = HashSet::new();
    for _ in 0..steps.len() {
        for step in steps {
            if step.depends_on.iter().all(|id| visited.contains(id)) { visited.insert(&step.id); }
        }
    }
    if visited.len() != steps.len() { return Err(invalid("计划依赖存在循环")); }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check { Aliases, Bound, Restore }

/// 核实全部证据并沿依赖传播待核验状态。
fn verify(plan: &mut ResearchPlan, messages: &[ChatMessage], artifacts: Option<&Artifacts<'_>>, check: Check) -> Result<(), AgentError> {
    let (labels, aliases) = tool_alias_map(messages);
    let valid = valid_evidence_ids(messages);
    for step in &mut plan.steps {
        let lookup = |key: &str| {
            let token = evidence::unbracket(key);
            let id = if check == Check::Aliases { aliases.get(token).map_or(token, String::as_str) } else { token };
            valid.contains(id).then(|| id.to_owned())
        };
        verify_step(step, lookup, &labels, artifacts, check)?;
    }
    for _ in 0..plan.steps.len() {
        let done: HashSet<_> = plan.steps.iter().filter(|s| s.status == PlanStepStatus::Completed).map(|s| s.id.clone()).collect();
        for s in &mut plan.steps {
            if matches!(s.status, PlanStepStatus::Completed | PlanStepStatus::InProgress)
                && s.depends_on.iter().any(|id| !done.contains(id)) {
                if check != Check::Restore { return Err(invalid(format!("步骤 {} 的依赖尚未完成", s.id))); }
                block(s, "依赖尚未完成");
            }
        }
    }
    Ok(())
}

/// 恢复丢失依据时保留描述并阻止直接重做。
fn verify_step(step: &mut PlanStep, lookup: impl Fn(&str) -> Option<String>, labels: &HashMap<String, String>,
    artifacts: Option<&Artifacts<'_>>, check: Check) -> Result<(), AgentError> {
    let legacy_aliases = step.evidence_call_ids.is_empty() && !step.evidence_ids.is_empty() && check == Check::Restore;
    let ids = if step.evidence_call_ids.is_empty() && check != Check::Bound {
        std::mem::take(&mut step.evidence_ids)
    } else { std::mem::take(&mut step.evidence_call_ids) };
    let refs = std::mem::take(&mut step.artifacts);
    step.evidence_call_ids = if legacy_aliases { Vec::new() } else { ids.iter().filter_map(|id| lookup(id)).collect() };
    step.evidence_ids = step.evidence_call_ids.iter().filter_map(|id| labels.get(id).cloned()).collect();
    step.artifacts = refs.iter().filter_map(|key| artifacts?.resolve(key).ok()).collect();
    let issue = if ids.len() != step.evidence_call_ids.len() {
        let hints = labels.iter().filter(|(id, _)| lookup(id).is_some()).map(|(_, label)| label.as_str()).take(6).collect::<Vec<_>>();
        Some(format!("证据 ID 无法核实，可用编号：{}", hints.join("、")))
    } else if refs.len() != step.artifacts.len() { Some("附件未在当前会话登记或文件已失效".into()) }
    else if step.status == PlanStepStatus::Completed && step.evidence_call_ids.is_empty() && step.artifacts.is_empty() {
        Some("完成步骤需要成功工具证据或已登记附件".into())
    } else { None };
    if let Some(issue) = issue {
        if check != Check::Restore { return Err(invalid(issue)); }
        block(step, &issue);
    }
    Ok(())
}

/// 标明待核验的依据及已有状态说明。
fn block(step: &mut PlanStep, reason: &str) {
    step.status = PlanStepStatus::Blocked;
    step.note = format!("待核验：{reason}。先核对已保存结果，避免重复写入。{}", step.note).chars().take(300).collect();
}

/// 从独立消息历史恢复最近的真实计划更新。
pub fn restore_plan(messages: &[ChatMessage]) -> Option<ResearchPlan> {
    restore(messages, None)
}

/// 从真实会话恢复计划并重新核验产物。
pub fn restore_session_plan(store: &SessionStore, session: &str, messages: &[ChatMessage]) -> Option<ResearchPlan> {
    let history = archive::history(store, session, messages, false);
    restore(&history, Some(Artifacts { store, session }))
}

/// 只从对应调用的成功更新回执恢复。
fn restore(messages: &[ChatMessage], artifacts: Option<Artifacts<'_>>) -> Option<ResearchPlan> {
    let updates = evidence::paired_ids(messages, true);
    for (index, msg) in messages.iter().enumerate().rev() {
        if !msg.tool_call_id.as_ref().is_some_and(|id| updates.contains(id)) { continue; }
        let prefix = &messages[..index];
        let Ok(value) = serde_json::from_str::<Value>(&msg.content) else { continue };
        if value["ok"] != true || evidence::failed_value(&value) { continue; }
        let Ok(mut plan) = shape(&value["plan"]) else { continue };
        if verify(&mut plan, prefix, artifacts.as_ref(), Check::Restore).is_ok() { return Some(plan); }
    }
    None
}

/// 返回会话计划工具定义。
pub fn plan_tool_definitions() -> Vec<crate::ToolDefinition> {
    crate::research_tools_schema::plan_session_write_schemas()
}

/// 注册兼容独立调用的计划工具。
pub fn register_plan_tools(reg: &mut ToolRegistry, plan: SharedPlanState, transcript: SharedTranscriptSlot) {
    register(reg, plan, transcript, None);
}

/// 注册实际模型会话的计划工具。
pub fn register_session_plan_tools(reg: &mut ToolRegistry, plan: SharedPlanState, transcript: SharedTranscriptSlot, store: SessionStore) {
    register(reg, plan, transcript, Some(store));
}

/// 读取计划或校验新提案后更新共享槽位。
fn register(reg: &mut ToolRegistry, plan: SharedPlanState, transcript: SharedTranscriptSlot, store: Option<SessionStore>) {
    let read = Arc::clone(&plan);
    let read_transcript = Arc::clone(&transcript);
    let read_store = store.clone();
    reg.register_read_tool("read_research_plan", "读取当前调研任务计划", false, false, move |_, session| {
        let current = read.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(mut plan) = current else { return Ok(json!({"plan":null,"message":"当前尚未建立调研计划"})) };
        let messages = read_transcript.lock().unwrap_or_else(|e| e.into_inner());
        let artifacts = read_store.as_ref().map(|store| Artifacts { store, session });
        verify_session(&mut plan, &messages, artifacts.as_ref(), Check::Restore)?;
        Ok(json!(plan))
    });
    reg.register_read_tool("update_research_plan", "更新调研任务计划并核验证据", false, false, move |args, session| {
        let messages = transcript.lock().unwrap_or_else(|e| e.into_inner());
        let artifacts = store.as_ref().map(|store| Artifacts { store, session });
        let check = if artifacts.is_some() { Check::Bound } else { Check::Aliases };
        let mut reviewed = shape(args)?;
        verify_session(&mut reviewed, &messages, artifacts.as_ref(), check)?;
        let value = json!({"ok":true,"plan":reviewed});
        if value.to_string().chars().count() > 9_000 { return Err(invalid("计划超过保存上限")); }
        *plan.lock().unwrap_or_else(|e| e.into_inner()) = Some(reviewed);
        Ok(value)
    });
}

/// 读写计划均复核当前分支的归档证据。
fn verify_session(plan: &mut ResearchPlan, messages: &[ChatMessage], artifacts: Option<&Artifacts<'_>>, check: Check) -> Result<(), AgentError> {
    let Some(context) = artifacts else { return verify(plan, messages, None, check) };
    let history = archive::history(context.store, context.session, messages, true);
    verify(plan, &history, artifacts, check)
}

/// 构造计划输入错误。
fn invalid(message: impl Into<String>) -> AgentError { AgentError::InvalidInput(message.into()) }
