//! 补齐断点工具回执并记录可重试的中断。

use super::{RecoveryReport, SessionDocument};
use crate::convert::ChatMessage;
use serde_json::json;

/// 清理运行标记并补齐断点工具结果。
pub(super) fn recover(mut doc: SessionDocument) -> RecoveryReport {
    let unfinished = seal_tool_batches(&mut doc.messages, "执行中断，结果未确认。请核对现有数据，勿自动重复写入。");
    let was_interrupted = doc.streaming || !unfinished.is_empty();
    doc.streaming = false;
    doc.compact_busy = false;
    if was_interrupted {
        doc.checkpoint_phase = "interrupted".into();
        doc.messages.push(ChatMessage {
            role: "error".into(), turn_id: last_turn_id(&doc),
            content: "上次回复中断，已保留保存的内容与工具结果。可重试继续。".into(), ..Default::default()
        });
    }
    RecoveryReport { document: doc, was_interrupted, unfinished_tool_call_ids: unfinished }
}

/// 优先沿用轮次标识，并兼容旧会话。
fn last_turn_id(doc: &SessionDocument) -> Option<String> {
    if !doc.turn_id.is_empty() { return Some(doc.turn_id.clone()); }
    doc.messages.iter().rev().find(|m| m.role == "user").and_then(|m| m.turn_id.clone())
}

/// 按相邻调用组补缺，允许不同轮重用调用号。
pub(crate) fn seal_tool_batches(messages: &mut Vec<ChatMessage>, reason: &str) -> Vec<String> {
    let mut missing = Vec::new();
    let mut index = 0;
    while index < messages.len() {
        if messages[index].role != "assistant" || messages[index].tool_calls.is_empty() { index += 1; continue; }
        let first_result = index + 1;
        let next = first_result + messages[first_result..].iter().take_while(|m| m.role == "tool").count();
        let results = unconfirmed_results(&messages[index], &messages[first_result..next], reason);
        missing.extend(results.iter().filter_map(|m| m.tool_call_id.clone()));
        index = next + results.len();
        messages.splice(next..next, results);
    }
    missing
}

/// 已保存的回执保持原样。
fn unconfirmed_results(assistant: &ChatMessage, results: &[ChatMessage], reason: &str) -> Vec<ChatMessage> {
    assistant.tool_calls.iter().filter(|call| !results.iter().any(|result| result.tool_call_id.as_deref() == Some(&call.id)))
        .map(|call| ChatMessage {
            role: "tool".into(), name: Some(call.function.name.clone()), tool_call_id: Some(call.id.clone()),
            content: json!({"ok": false, "status": "interrupted", "error": reason}).to_string(),
            turn_id: assistant.turn_id.clone(), ..Default::default()
        }).collect()
}
