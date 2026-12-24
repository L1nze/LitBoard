//! 从配对调用核验计划证据，并区分请求编号和持久身份。

use crate::{AgentError, ChatMessage};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// 全量或请求窗口内的工具结果编号。
pub fn tool_alias_map(messages: &[ChatMessage]) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut forward = HashMap::new();
    let mut reverse = HashMap::new();
    for (index, id) in messages.iter().filter(|m| m.role == "tool")
        .filter_map(|m| m.tool_call_id.as_ref()).enumerate()
    {
        let alias = format!("c{}", index + 1);
        forward.insert(id.clone(), alias.clone());
        reverse.insert(alias, id.clone());
    }
    (forward, reverse)
}

/// 识别与调用配对的唯一成功回执。
pub fn valid_evidence_ids(messages: &[ChatMessage]) -> HashSet<String> {
    paired_ids(messages, false)
}

/// 区分计划更新与普通证据的成功配对。
pub(super) fn paired_ids(messages: &[ChatMessage], plans: bool) -> HashSet<String> {
    let mut seen = HashSet::new();
    let mut repeated = HashSet::new();
    let mut valid = HashSet::new();
    let mut pending = HashMap::new();
    for msg in messages {
        if msg.role != "tool" {
            pending.clear();
            if msg.role == "assistant" {
                for call in &msg.tool_calls {
                    if !seen.insert(&call.id) { repeated.insert(&call.id); }
                    pending.insert(&call.id, (&call.function.name, &msg.turn_id));
                }
            }
        } else if let Some(id) = &msg.tool_call_id {
            if let Some((name, turn)) = pending.remove(id) {
                let same_turn = msg.turn_id.is_none() || turn.is_none() || turn == &msg.turn_id;
                let success = if plans { name == "update_research_plan" } else { is_successful_tool_result(msg) };
                if same_turn && msg.name.as_ref() == Some(name) && success && !id.is_empty() {
                    valid.insert(id.clone());
                }
            } else { repeated.insert(id); }
        }
    }
    valid.retain(|id| !repeated.contains(id));
    valid
}

/// 拒绝失败、取消和空回执。
pub fn is_successful_tool_result(msg: &ChatMessage) -> bool {
    if msg.role != "tool" || msg.content.ends_with("\n…[工具结果已截断]")
        || matches!(msg.name.as_deref(), Some("read_research_plan" | "update_research_plan")) {
        return false;
    }
    match serde_json::from_str::<Value>(&msg.content) {
        Ok(Value::Bool(false) | Value::Null) => false,
        Ok(Value::String(s)) => successful_text(&s),
        Ok(value) => !failed_value(&value),
        Err(_) => successful_text(&msg.content),
    }
}

/// 匹配旧会话中的文本失败回执。
fn successful_text(text: &str) -> bool {
    let value = text.trim_start_matches(|c: char| c.is_whitespace() || "（([".contains(c));
    let lower = value.to_ascii_lowercase();
    !value.is_empty() && !["error", "failed", "canceled", "cancelled", "interrupted", "not executed", "the user cancel",
        "错误", "失败", "已取消", "已停止", "未执行", "未确认", "用户取消", "用户拒绝", "当前环境不支持",
        "工具执行失败", "执行中断", "执行被中断", "检查点保存失败", "该轮已停止", "缺少会话上下文"]
        .iter().any(|prefix| lower.starts_with(prefix))
}

/// 识别结构化失败及全失败批次。
pub(super) fn failed_value(value: &Value) -> bool {
    ["ok", "success", "saved"].iter().any(|key| value[key] == false)
        || ["denied", "cancelled", "canceled", "stopped", "interrupted", "unconfirmed"].iter().any(|key| value[key] == true)
        || value["confirmed"] == false || !value["error"].is_null()
        || value["status"].as_str().is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(),
            "error" | "failed" | "cancelled" | "canceled" | "interrupted" | "stopped" | "unconfirmed" | "skipped" | "not_executed" | "unsupported" | "binary" | "too_large"))
        || value["results"].as_array().is_some_and(|rows| !rows.is_empty() && rows.iter().all(|row| row.is_null() || failed_value(row)))
        || (value["renderedPages"].as_array().is_some_and(Vec::is_empty)
            && value["failures"].as_array().is_some_and(|v| !v.is_empty()))
        || (value["staged"] == 0 && value["errors"].as_array().is_some_and(|v| !v.is_empty()))
}

/// 解析证据列表并合并新旧字段。
pub(super) fn evidence_tokens(step: &Value) -> Result<Vec<String>, AgentError> {
    if step.get("evidenceCallIds").is_some() { return super::strings(step, "evidenceCallIds"); }
    let mut ids = Vec::new();
    for key in ["evidenceIds", "evidence_ids"] {
        ids.extend(super::strings(step, key)?);
    }
    Ok(ids)
}

/// 去除展示时的证据编号括号。
pub(super) fn unbracket(id: &str) -> &str {
    id.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(id)
}

/// 在模型看到的窗口中解析编号。
pub(crate) fn bind_request_evidence(raw: &mut Value, aliases: &HashMap<String, String>) -> Result<(), AgentError> {
    let Some(steps) = raw.get_mut("steps").and_then(Value::as_array_mut) else { return Ok(()) };
    for step in steps.iter_mut().filter(|s| s.is_object()) {
        let ids = evidence_tokens(step)?.into_iter().map(|id| {
            let token = unbracket(&id);
            let numbered = token.strip_prefix('c').is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
            if numbered {
                aliases.get(token).cloned().ok_or_else(|| super::invalid(format!("本次请求没有证据编号 {token}")))
            } else { Ok(token.to_owned()) }
        }).collect::<Result<Vec<_>, _>>()?;
        step.as_object_mut().expect("object").remove("evidenceIds");
        step.as_object_mut().expect("object").remove("evidence_ids");
        step["evidenceCallIds"] = serde_json::json!(ids);
    }
    Ok(())
}
