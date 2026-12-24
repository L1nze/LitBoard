//! 将会话登记与工具回执投影为可点击文件名。

use litboard_agent::SessionDocument;
use litboard_agent::file_tools::session_links::session_attachment_link;
use litboard_platform::deep_link::{FileLinkTarget, parse_file_link};
use litboard_ui::ai_state::{AgentMessageView, AgentSavedAttachment, AgentToolCallView};
use serde_json::Value;
use std::collections::HashSet;

/// 仅展示会话已保存的附件。
pub(super) fn saved_attachments(doc: &SessionDocument) -> Vec<AgentSavedAttachment> {
    doc.attachments.iter().filter_map(|att| {
        let link = session_attachment_link(&doc.id, &att.rel_path)?;
        let FileLinkTarget::SessionFile { name, .. } = parse_file_link(&link)? else { return None };
        let caption = if att.name.trim().is_empty() { name } else { att.name.clone() };
        let details = if att.label.is_empty() { format!("{} B", att.size) }
            else { format!("{} · {} B", att.label, att.size) };
        Some(AgentSavedAttachment { caption, details, link })
    }).collect()
}

/// 合并历史气泡并保留各批工具回执。
pub(super) fn project_agent_messages(doc: &SessionDocument) -> Vec<AgentMessageView> {
    let mut out: Vec<AgentMessageView> = Vec::new();
    for (index, m) in doc.messages.iter().enumerate().filter(|(_, m)| m.role != "tool" && m.role != "system") {
        let calls = project_tool_calls(doc, index);
        if m.role == "assistant" && let Some(prev) = out.last_mut().filter(|p| p.role == "assistant") {
            prev.tool_calls.extend(calls);
            if let Some(r) = &m.reasoning { prev.reasoning = Some(prev.reasoning.take().map_or_else(|| r.clone(), |a| format!("{a}\n{r}"))); }
            if !m.content.is_empty() { prev.content = if prev.content.is_empty() { m.content.clone() } else { format!("{}\n\n{}", prev.content, m.content) }; }
        } else {
            out.push(AgentMessageView { role: m.role.clone(), content: m.content.clone(), reasoning: m.reasoning.clone(), tool_calls: calls });
        }
    }
    out
}

/// 将结果关联到相邻调用并标记中断。
fn project_tool_calls(doc: &SessionDocument, index: usize) -> Vec<AgentToolCallView> {
    doc.messages[index].tool_calls.iter().map(|call| {
        let receipt = doc.messages[index + 1..].iter().take_while(|m| m.role == "tool")
            .find(|m| m.tool_call_id.as_deref() == Some(call.id.as_str()));
        let raw = receipt.map_or("", |m| m.content.as_str());
        let value = serde_json::from_str::<Value>(raw).ok();
        let interrupted = receipt.is_none() || value.as_ref().is_some_and(|v| v["status"] == "interrupted");
        let summary = if interrupted { value.as_ref().and_then(|v| v["error"].as_str()).unwrap_or("执行结果未确认") } else { raw };
        AgentToolCallView {
            id: call.id.clone(), name: call.function.name.clone(), args: call.function.arguments.clone(),
            summary: summary.chars().take(160).collect(), finished: !interrupted, interrupted,
            saved_files: receipt_files(&call.function.name, raw, &doc.id),
        }
    }).collect()
}

/// 提取文件工具的已保存回执链接。
fn receipt_files(tool: &str, raw: &str, doc_id: &str) -> Vec<AgentSavedAttachment> {
    if !matches!(tool, "edit_file" | "download_pdfs" | "add_pdfs_to_folder" | "graph_visualize" | "build_graph" | "fetch_page") {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(raw) else { return Vec::new() };
    let entries = if let Some(items) = value.get("results").or_else(|| value.get("files")).and_then(Value::as_array) {
        items.iter().collect::<Vec<_>>()
    } else { vec![&value] };
    let mut seen = HashSet::new();
    entries.into_iter().filter_map(|entry| receipt_file(entry, doc_id))
        .filter(|(_, link)| seen.insert(link.clone()))
        .map(|(caption, link)| AgentSavedAttachment { caption, details: String::new(), link }).collect()
}

/// 校验回执的链接身份并挑选显示名。
fn receipt_file(entry: &Value, doc_id: &str) -> Option<(String, String)> {
    if entry["ok"] == false && entry["committed"] != true { return None; }
    let link = ["openLink", "link"].iter().find_map(|key| {
        let raw = entry[*key].as_str()?;
        let url = litboard_ui::markdown_link(raw).map_or(raw, |(_, url, _)| url);
        parse_file_link(url).map(|_| url.to_owned())
    }).or_else(|| {
        let file = ["snapshot", "savedTo", "file"].iter().find_map(|key| entry[*key].as_str())?;
        session_attachment_link(doc_id, file)
    })?;
    let default = match parse_file_link(&link)? {
        FileLinkTarget::SessionFile { session_id, name } if session_id == doc_id => name,
        FileLinkTarget::Output { session_id, .. } if session_id == doc_id => "已保存文件".into(),
        FileLinkTarget::Item { .. } => "文献附件".into(),
        _ => return None,
    };
    let name = ["fileName", "name", "title"].iter().find_map(|k| entry[*k].as_str()).map_or(default, str::to_owned);
    Some((name, link))
}
