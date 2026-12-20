//! 可核验的调研任务计划与 `[cN]` 工具证据链校验（对齐原版 `js/agentplan.js`）。

use crate::convert::ChatMessage;
use crate::error::AgentError;
use crate::tools::ToolRegistry;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// 单个调研步骤状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStepStatus {
    /// 待执行。
    Pending,
    /// 进行中（同一时刻最多 1 步）。
    InProgress,
    /// 已完成（必须关联至少 1 条已成功执行的工具调用证据）。
    Completed,
    /// 受阻。
    Blocked,
}

/// 调研计划中的单个步骤。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanStep {
    /// 步骤唯一短标识（1..=64 非空白字符）。
    pub id: String,
    /// 步骤描述（1..=180 字符）。
    pub content: String,
    /// 当前状态。
    pub status: PlanStepStatus,
    /// 支撑完成的工具调用证据短别名（如 `c1`、`c2`）。
    #[serde(default)]
    pub evidence_ids: Vec<String>,
    /// 可选简短备注。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// 会话级调研任务计划。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchPlan {
    /// 调研总目标（1..=300 字符）。
    pub goal: String,
    /// 有序步骤清单（最多 12 步）。
    pub steps: Vec<PlanStep>,
}

/// 跨线程共享的调研计划槽位与实时消息快照槽位。
pub type SharedPlanState = Arc<Mutex<Option<ResearchPlan>>>;
/// 供计划校验读取当前轮实时工具历史的共享槽位。
pub type SharedTranscriptSlot = Arc<Mutex<Vec<ChatMessage>>>;

/// 建立全历史 `tool` 消息的短别名双向映射（`call_id -> c1` 与 `c1 -> call_id`）。
pub fn tool_alias_map(messages: &[ChatMessage]) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut by_id = HashMap::new();
    let mut by_alias = HashMap::new();
    let mut seq = 0usize;
    for msg in messages {
        if msg.role == "tool" && let Some(cid) = &msg.tool_call_id {
            seq += 1;
            let alias = format!("c{seq}");
            by_id.insert(cid.clone(), alias.clone());
            by_alias.insert(alias, cid.clone());
        }
    }
    (by_id, by_alias)
}

/// 判断单条工具返回是否属于可作完成证据的成功结果。
pub fn is_successful_tool_result(msg: &ChatMessage) -> bool {
    if msg.role != "tool" || msg.content.trim().is_empty() {
        return false;
    }
    if matches!(msg.name.as_deref(), Some("read_research_plan" | "update_research_plan")) {
        return false;
    }
    if let Ok(val) = serde_json::from_str::<Value>(&msg.content) {
        if val.get("ok") == Some(&Value::Bool(false)) || val.get("denied") == Some(&Value::Bool(true)) {
            return false;
        }
        if val.get("error").is_some_and(|e| !e.is_null()) {
            return false;
        }
    }
    true
}

/// 收集当前对话中全部合法成功工具调用的 `call_id` 集合。
pub fn valid_evidence_ids(messages: &[ChatMessage]) -> HashSet<String> {
    let mut ids = HashSet::new();
    for msg in messages {
        if is_successful_tool_result(msg) && let Some(cid) = &msg.tool_call_id {
            ids.insert(cid.clone());
        }
    }
    ids
}

/// 校验并解析模型提交的 `update_research_plan` 载荷（强制校验 `completed` 步骤的证据链）。
pub fn validate_plan_update(raw: &Value, messages: &[ChatMessage]) -> Result<ResearchPlan, AgentError> {
    let goal = raw.get("goal").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if goal.is_empty() || goal.chars().count() > 300 {
        return Err(AgentError::InvalidInput("计划 goal 需为 1–300 字非空文本".into()));
    }
    let arr = raw.get("steps").and_then(Value::as_array)
        .filter(|a| !a.is_empty() && a.len() <= 12)
        .ok_or_else(|| AgentError::InvalidInput("steps 需包含 1–12 个步骤".into()))?;
    let (by_id, by_alias) = tool_alias_map(messages);
    let valid_ids = valid_evidence_ids(messages);
    let (mut steps, mut used_ids, mut in_prog) = (Vec::with_capacity(arr.len()), HashSet::new(), 0usize);
    for (idx, item) in arr.iter().enumerate() {
        let step = parse_and_check_step(item, idx, &by_id, &by_alias, &valid_ids, messages)?;
        if !used_ids.insert(step.id.clone()) {
            return Err(AgentError::InvalidInput(format!("步骤 id 重复：{}", step.id)));
        }
        if step.status == PlanStepStatus::InProgress {
            in_prog += 1;
        }
        steps.push(step);
    }
    if in_prog > 1 {
        return Err(AgentError::InvalidInput("同一时刻最多只能有 1 个 in_progress 步骤".into()));
    }
    Ok(ResearchPlan { goal: goal.to_string(), steps })
}

/// 解析单个计划步骤并校验状态与 `[cN]` 证据引用。
fn parse_and_check_step(
    item: &Value,
    idx: usize,
    by_id: &HashMap<String, String>,
    by_alias: &HashMap<String, String>,
    valid_ids: &HashSet<String>,
    messages: &[ChatMessage],
) -> Result<PlanStep, AgentError> {
    let id = item.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .map(str::to_string).unwrap_or_else(|| format!("step-{}", idx + 1));
    if id.chars().count() > 64 || id.chars().any(char::is_whitespace) {
        return Err(AgentError::InvalidInput(format!("步骤 id 无效：{id}")));
    }
    let content = item.get("content").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if content.is_empty() || content.chars().count() > 180 {
        return Err(AgentError::InvalidInput("步骤 content 需为 1–180 字".into()));
    }
    let status = parse_step_status(item.get("status").and_then(Value::as_str).unwrap_or("pending"))?;
    let note = item.get("note").and_then(Value::as_str).unwrap_or("").trim().chars().take(300).collect();
    let evidence_ids = resolve_step_evidence(item, status, by_id, by_alias, valid_ids, messages)?;
    Ok(PlanStep { id, content: content.to_string(), status, evidence_ids, note })
}

/// 解析步骤状态枚举。
fn parse_step_status(raw: &str) -> Result<PlanStepStatus, AgentError> {
    match raw {
        "pending" => Ok(PlanStepStatus::Pending),
        "in_progress" => Ok(PlanStepStatus::InProgress),
        "completed" => Ok(PlanStepStatus::Completed),
        "blocked" => Ok(PlanStepStatus::Blocked),
        other => Err(AgentError::InvalidInput(format!("未知步骤状态：{other}"))),
    }
}

/// 核验步骤声明的证据 ID 均为当前会话内真实成功工具调用，并统一归一化为 `[cN]` 短别名。
fn resolve_step_evidence(
    item: &Value,
    status: PlanStepStatus,
    by_id: &HashMap<String, String>,
    by_alias: &HashMap<String, String>,
    valid_ids: &HashSet<String>,
    messages: &[ChatMessage],
) -> Result<Vec<String>, AgentError> {
    let raw_list: Vec<String> = item.get("evidenceIds").or_else(|| item.get("evidence_ids"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(|s| s.trim().trim_matches(|c| c == '[' || c == ']').to_string()).collect())
        .unwrap_or_default();
    let mut normalized = Vec::new();
    for token in raw_list {
        let resolved_id = by_alias.get(&token).cloned().unwrap_or(token);
        if !valid_ids.contains(&resolved_id) {
            return Err(AgentError::InvalidInput(format!(
                "无效证据 ID（未找到成功工具调用），可用近期证据：{}", recent_evidence_hint(messages, by_id, valid_ids)
            )));
        }
        let alias = by_id.get(&resolved_id).cloned().unwrap_or(resolved_id);
        if !normalized.contains(&alias) {
            normalized.push(alias);
        }
    }
    if status == PlanStepStatus::Completed && normalized.is_empty() {
        return Err(AgentError::InvalidInput(format!(
            "completed 步骤必须附带至少 1 个已成功工具的 evidenceIds（例如 {}）",
            recent_evidence_hint(messages, by_id, valid_ids)
        )));
    }
    Ok(normalized)
}

/// 列出近期可用成功证据提示（`c1=find_literature`）。
fn recent_evidence_hint(messages: &[ChatMessage], by_id: &HashMap<String, String>, valid: &HashSet<String>) -> String {
    let hints: Vec<String> = messages.iter().rev()
        .filter(|m| m.role == "tool" && m.tool_call_id.as_ref().is_some_and(|id| valid.contains(id)))
        .take(6)
        .map(|m| {
            let cid = m.tool_call_id.as_deref().unwrap_or("");
            format!("{}={}", by_id.get(cid).map(String::as_str).unwrap_or("?"), m.name.as_deref().unwrap_or("tool"))
        }).collect();
    if hints.is_empty() { "尚无已成功工具调用".into() } else { hints.into_iter().rev().collect::<Vec<_>>().join("、") }
}

/// 在 `ToolRegistry` 上注册 `read_research_plan` 与 `update_research_plan` 工具。
pub fn register_plan_tools(
    reg: &mut ToolRegistry,
    plan_slot: SharedPlanState,
    transcript_slot: SharedTranscriptSlot,
) {
    let p_read = Arc::clone(&plan_slot);
    reg.register_read_tool("read_research_plan", "读取当前调研任务计划", false, false, move |_, _| {
        let guard = p_read.lock().unwrap_or_else(|e| e.into_inner());
        Ok(match guard.as_ref() {
            Some(plan) => serde_json::to_value(plan).unwrap_or_else(|_| json!({})),
            None => json!({ "plan": null, "message": "当前尚未建立调研计划" }),
        })
    });
    reg.register_read_tool("update_research_plan", "更新调研任务计划（校验证据链）", false, false, move |args, _| {
        let msgs = transcript_slot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let plan = validate_plan_update(args, &msgs)?;
        let out = serde_json::to_value(&plan).unwrap_or_else(|_| json!({}));
        *plan_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(plan);
        Ok(json!({ "ok": true, "plan": out }))
    });
}
