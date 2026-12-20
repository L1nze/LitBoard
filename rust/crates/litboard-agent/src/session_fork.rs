//! 会话消息分叉（fork）：保持工具调用配对完整、隔离运行状态、重写会话引用并安全复制附件。

use crate::convert::ChatMessage;
use crate::error::AgentError;
use crate::session_fs::resolve_safe_attachment_path;
use crate::session_store::SessionStore;
use crate::session_types::{
    ForkOrigin, SessionDocument, SessionIndexEntry, generate_session_id, sanitize_session_for_disk,
    utc_date_and_iso_now,
};
use std::fs;

/// 对纯内存会话文档执行分叉，校验消息配对完整性并重写内嵌会话引用。
pub fn fork_document(
    source: &SessionDocument,
    new_id: &str,
    new_title: Option<&str>,
    message_index: Option<usize>,
) -> Result<SessionDocument, AgentError> {
    if source.id.is_empty() || new_id.is_empty() || source.id == new_id {
        return Err(AgentError::InvalidInput("无效的分叉会话身份".to_string()));
    }
    if source.streaming || source.compact_busy {
        return Err(AgentError::SessionBusy("会话正在生成或压缩，暂不可分叉".to_string()));
    }
    let (kept_messages, cutoff) = slice_valid_messages(&source.messages, message_index)?;
    let (_, now_iso) = utc_date_and_iso_now();
    let title = new_title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(80).collect())
        .unwrap_or_else(|| source.title.clone());
    let mut doc = source.clone();
    doc.id = new_id.to_string();
    doc.title = title;
    doc.created_at = now_iso.clone();
    doc.updated_at = now_iso;
    doc.turn_id.clear();
    doc.streaming = false;
    doc.compact_busy = false;
    doc.checkpoint_phase.clear();
    doc.forked_from = Some(ForkOrigin { session_id: source.id.clone(), message_index: cutoff });
    doc.messages = kept_messages;
    rewrite_session_refs(&mut doc, &source.id, new_id);
    Ok(doc)
}

/// 截取到目标消息并自动延展包含紧随的 `tool` 结果组，随后校验配对完整性。
fn slice_valid_messages(
    messages: &[ChatMessage],
    selected: Option<usize>,
) -> Result<(Vec<ChatMessage>, usize), AgentError> {
    if messages.is_empty() {
        if selected.is_some() {
            return Err(AgentError::InvalidInput("空会话无法按消息下标分叉".to_string()));
        }
        return Ok((Vec::new(), 0));
    }
    let mut cutoff = match selected {
        Some(idx) if idx < messages.len() => idx,
        Some(_) => return Err(AgentError::InvalidInput("分叉消息下标越界".to_string())),
        None => messages.len() - 1,
    };
    while cutoff + 1 < messages.len() && messages[cutoff + 1].role == "tool" {
        cutoff += 1;
    }
    let sliced = messages[..=cutoff].to_vec();
    verify_tool_call_pairing(&sliced)?;
    Ok((sliced, cutoff))
}

/// 校验每条 `assistant.tool_calls` 与后续 `tool` 响应严格一一配对。
fn verify_tool_call_pairing(messages: &[ChatMessage]) -> Result<(), AgentError> {
    let mut pending: Vec<&str> = Vec::new();
    for msg in messages {
        if msg.role == "tool" {
            let cid = msg.tool_call_id.as_deref().unwrap_or("");
            let Some(pos) = pending.iter().position(|&id| id == cid) else {
                return Err(AgentError::InvalidInput(format!("存在未配对的工具结果：{cid}")));
            };
            pending.remove(pos);
        } else {
            if !pending.is_empty() {
                return Err(AgentError::InvalidInput("存在未完成的工具调用组，无法分叉".to_string()));
            }
            if msg.role == "assistant" {
                pending = msg.tool_calls.iter().map(|c| c.id.as_str()).collect();
            }
        }
    }
    if !pending.is_empty() {
        return Err(AgentError::InvalidInput("末尾存在未收到结果的工具调用，无法分叉".to_string()));
    }
    Ok(())
}

/// 将文档正文与工具参数中指向旧会话的引用改写为新会话 ID。
fn rewrite_session_refs(doc: &mut SessionDocument, old_id: &str, new_id: &str) {
    let replace = |text: &mut String| {
        *text = text
            .replace(&format!("session:{old_id}|"), &format!("session:{new_id}|"))
            .replace(&format!("litboard://open/output/{old_id}/"), &format!("litboard://open/output/{new_id}/"))
            .replace(&format!("litboard://open/session-file/{old_id}/"), &format!("litboard://open/session-file/{new_id}/"));
    };
    for msg in &mut doc.messages {
        replace(&mut msg.content);
        if let Some(r) = &mut msg.reasoning {
            replace(r);
        }
        for call in &mut msg.tool_calls {
            replace(&mut call.function.arguments);
        }
    }
}

impl SessionStore {
    /// 在磁盘上分叉会话：安全复制 `附件/` 文件并写入新 `session.json`，失败自动回滚目录。
    pub fn fork(
        &self,
        source_id: &str,
        new_title: Option<&str>,
        message_index: Option<usize>,
    ) -> Result<(SessionIndexEntry, SessionDocument), AgentError> {
        let src_entry = self.find_entry(source_id)?;
        let src_doc = self.read(source_id)?;
        let new_id = generate_session_id();
        let forked = fork_document(&src_doc, &new_id, new_title, message_index)?;
        let (date_dir, _) = utc_date_and_iso_now();
        let new_rel = self.reserve_dir(&date_dir, &forked.title)?;
        let src_dir = self.sessions_root().join(&src_entry.dir);
        let dst_dir = self.sessions_root().join(&new_rel);
        let copy_res = copy_attachments(&src_dir, &dst_dir, &forked);
        if let Err(err) = copy_res {
            let _ = fs::remove_dir_all(&dst_dir);
            return Err(err);
        }
        let clean = sanitize_session_for_disk(forked, 12_000);
        if let Err(err) = self.write_session_file(&new_rel, &clean) {
            let _ = fs::remove_dir_all(&dst_dir);
            return Err(err);
        }
        let entry = SessionIndexEntry {
            id: clean.id.clone(),
            title: clean.title.clone(),
            dir: new_rel,
            created_at: clean.created_at.clone(),
            updated_at: clean.updated_at.clone(),
            msg_count: clean.messages.len(),
        };
        if let Err(err) = self.upsert_index_entry(entry.clone()) {
            let _ = fs::remove_dir_all(&dst_dir);
            return Err(err);
        }
        Ok((entry, clean))
    }
}

/// 复制源会话全部已登记附件到目标分叉目录，严格限制在 `附件/` 内。
fn copy_attachments(src_dir: &std::path::Path, dst_dir: &std::path::Path, doc: &SessionDocument) -> Result<(), AgentError> {
    if doc.attachments.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dst_dir.join("附件"))?;
    for att in &doc.attachments {
        let from = resolve_safe_attachment_path(src_dir, &att.rel_path)?;
        let to = resolve_safe_attachment_path(dst_dir, &att.rel_path)?;
        fs::copy(&from, &to)?;
    }
    Ok(())
}
