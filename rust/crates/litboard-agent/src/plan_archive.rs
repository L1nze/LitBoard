//! 仅沿当前分支的压缩记录复核归档工具历史。

use crate::{AgentError, ChatMessage, SessionDocument, SessionStore};
use crate::session_types::SessionIndex;
use litboard_reader_pdf::sha256_hex;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// 与当前摘要及上次压缩绑定的归档引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanArchive {
    id: String,
    split: usize,
    summary: String,
    digest: String,
}

impl PlanArchive {
    /// 绑定此次压缩实际保存的分叉快照。
    pub(crate) fn bind(next: &mut SessionDocument, archive: &SessionDocument, split: usize) -> Result<(), AgentError> {
        let mut link = Self { id: archive.id.clone(), split, summary: summary_hash(&next.messages[0]), digest: String::new() };
        link.digest = link.hash(&next.id, archive, next.plan_archives.last())?;
        next.plan_archives.push(link);
        Ok(())
    }

    /// 校验来源、截断位置、内容和前一链接。
    fn hash(&self, session: &str, archive: &SessionDocument, previous: Option<&Self>) -> Result<String, AgentError> {
        let facts = (session, &self.id, self.split, &self.summary, previous, &archive.forked_from, &archive.messages);
        Ok(sha256_hex(&serde_json::to_vec(&facts)?))
    }

    /// 校对原始分叉身份及当前摘要。
    fn matches(&self, session: &str, archive: &SessionDocument, previous: Option<&Self>, summary: &ChatMessage) -> bool {
        archive.id == self.id && self.id != session && self.split > 0 && self.split < archive.messages.len()
            && archive.forked_from.as_ref().is_some_and(|origin| {
                origin.session_id == session && origin.message_index.checked_add(1) == Some(archive.messages.len())
            }) && self.summary == summary_hash(summary)
            && self.hash(session, archive, previous).is_ok_and(|hash| hash == self.digest)
    }
}

/// 摘要身份只用于本地校验。
fn summary_hash(message: &ChatMessage) -> String {
    sha256_hex(message.content.as_bytes())
}

/// 按已登记身份读取主文件，拒绝回退旧副本。
fn read_archive(store: &SessionStore, id: &str) -> Option<SessionDocument> {
    let _guard = crate::session_store::lock_session_store();
    let index: SessionIndex = serde_json::from_slice(&std::fs::read(store.index_path()).ok()?).ok()?;
    let entry = index.sessions.iter().find(|entry| entry.id == id)?;
    let root = store.sessions_root().canonicalize().ok()?;
    let path = crate::session_fs::checked_session_path(&root, entry).ok()?;
    serde_json::from_slice(&std::fs::read(path.join("session.json")).ok()?).ok()
}

/// 仅在计划复核时串接各次被折叠的前缀。
fn prefixes(store: &SessionStore, doc: &SessionDocument) -> Option<Vec<ChatMessage>> {
    let mut summary = doc.messages.first()?.clone();
    let mut segments = Vec::new();
    for (index, link) in doc.plan_archives.iter().enumerate().rev() {
        let previous = index.checked_sub(1).map(|i| &doc.plan_archives[i]);
        let Some(mut archive) = read_archive(store, &link.id) else { break };
        if !link.matches(&doc.id, &archive, previous, &summary) { break; }
        archive.messages.truncate(link.split);
        crate::session_fork::rewrite_session_refs(&mut archive, &link.id, &doc.id);
        if previous.is_some() { summary = archive.messages.remove(0); }
        segments.push(archive.messages);
    }
    if segments.is_empty() { return None; }
    Some(segments.into_iter().rev().flatten().collect())
}

/// 只在当前会话的压缩摘要仍保留时复核。
pub(super) fn history<'a>(store: &SessionStore, session: &str, messages: &'a [ChatMessage], live: bool) -> Cow<'a, [ChatMessage]> {
    let current = Cow::Borrowed(messages);
    let window = if messages.first().is_some_and(|m| m.role == "system") { &messages[1..] } else { messages };
    if !window.first().is_some_and(|m| m.content.starts_with("### 上下文压缩摘要\n")) { return current; }
    let Ok(doc) = store.read(session) else { return current };
    if doc.id != session || doc.plan_archives.is_empty() || doc.messages.first() != window.first() { return current; }
    if !live && doc.messages != window { return current; }
    if live && !matches_transcript(&doc.messages, window) { return current; }
    let Some(mut prefix) = prefixes(store, &doc) else { return current };
    prefix.extend_from_slice(&window[1..]);
    Cow::Owned(prefix)
}

/// 核对运行时未被改写的工具历史。
fn matches_transcript(saved: &[ChatMessage], window: &[ChatMessage]) -> bool {
    let mut actual = window.iter().filter(|m| m.role != "error");
    saved.iter().filter(|m| m.role != "error").all(|msg| actual.next().is_some_and(|m| {
        m.role == msg.role && m.turn_id == msg.turn_id && m.tool_calls == msg.tool_calls
            && m.name == msg.name && m.tool_call_id == msg.tool_call_id
            && (m.role == "user" || m.content == msg.content)
    }))
}
