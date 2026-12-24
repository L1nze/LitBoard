//! 会话上下文压缩、估算 token 与原文归档。

use crate::budget::estimate_tokens;
use crate::convert::ChatMessage;
use crate::error::AgentError;
use crate::session_store::SessionStore;
use crate::session_types::SessionIndexEntry;

/// 单次上下文压缩的产出与 token 统计。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionResult {
    /// 压缩后的上下文消息列表（顶部摘要 + 保留的近期完整消息）。
    pub compacted_messages: Vec<ChatMessage>,
    /// 被合并进摘要的旧消息条数。
    pub summarized_count: usize,
    /// 压缩前估算总 token 数。
    pub before_tokens: u64,
    /// 压缩后估算总 token 数。
    pub after_tokens: u64,
    /// 生成的摘要正文。
    pub summary_text: String,
}

/// 估算一组消息的总 token 数。
pub fn estimate_messages_tokens(messages: &[ChatMessage]) -> u64 {
    messages
        .iter()
        .map(|m| {
            let base = estimate_tokens(&m.content);
            let reason = m.reasoning.as_deref().map(estimate_tokens).unwrap_or(0);
            let calls: u64 = m
                .tool_calls
                .iter()
                .map(|c| estimate_tokens(&c.function.name) + estimate_tokens(&c.function.arguments))
                .sum();
            base + reason + calls + 4 + 1000 * m.media.len() as u64
        })
        .sum()
}

/// 将较旧对话折叠为一条紧凑摘要消息，保留最近 `keep_recent` 条消息完整上下文。
pub fn compact_messages(messages: &[ChatMessage], keep_recent: usize) -> Option<CompactionResult> {
    let keep = keep_recent.max(2);
    if messages.len() <= keep + 1 {
        return None;
    }
    let split = safe_split_index(messages, messages.len() - keep);
    if split == 0 {
        return None;
    }
    let before_tokens = estimate_messages_tokens(messages);
    let body = summarize_older_messages(&messages[..split]);
    let draft = format!("### 上下文压缩摘要\n> 已合并较旧的 **{split}** 条对话记录，原始完整记录已保留在历史存档中。\n\n{body}");
    let mut compacted = vec![ChatMessage { role: "assistant".into(), content: draft, ..Default::default() }];
    compacted.extend_from_slice(&messages[split..]);
    let after = estimate_messages_tokens(&compacted);
    let summary_text = format!("{}\n\n- 估算 Token：`{before_tokens}` → `约 {after}`", compacted[0].content);
    compacted[0].content = summary_text.clone();
    let after_tokens = estimate_messages_tokens(&compacted);
    (after_tokens < before_tokens).then_some(CompactionResult {
        compacted_messages: compacted, summarized_count: split, before_tokens, after_tokens, summary_text,
    })
}

/// 将当前会话原文归档为历史分叉快照，再以压缩摘要更新当前会话。
pub fn compact_session_with_archive(
    store: &SessionStore,
    session_id: &str,
    keep_recent: usize,
) -> Result<Option<(SessionIndexEntry, CompactionResult)>, AgentError> {
    let _lock = store.try_run_lock(session_id)?;
    let doc = crate::CheckpointManager::new(store.clone()).recover_locked(session_id)?.document;
    compact_locked(store, &doc, keep_recent)
}

/// 在运行锁内归档所见历史并提交压缩。
pub fn compact_locked(
    store: &SessionStore, doc: &crate::SessionDocument, keep_recent: usize,
) -> Result<Option<(SessionIndexEntry, CompactionResult)>, AgentError> {
    let Some(result) = compact_messages(&doc.messages, keep_recent) else { return Ok(None); };
    let archive_title = format!("{} (压缩前存档)", doc.title);
    let (archive_entry, archive) = store.fork_if_unchanged(doc, Some(&archive_title), None)?;
    let mut next = doc.clone();
    next.messages = result.compacted_messages.clone();
    crate::plan::PlanArchive::bind(&mut next, &archive, result.summarized_count)?;
    if let Err(err) = store.commit_compaction(doc, next) {
        if matches!(err, AgentError::SessionBusy(_)) { store.delete_many(&[archive_entry.id])?; }
        return Err(err);
    }
    Ok(Some((archive_entry, result)))
}

/// 从真实用户消息处切分完整轮次。
fn safe_split_index(messages: &[ChatMessage], split: usize) -> usize {
    crate::session_types::user_turn_indices(&messages[..=split]).last().unwrap_or(0)
}

/// 将旧消息列表提炼为要点清单，控制单条摘录长度与总条数。
fn summarize_older_messages(older: &[ChatMessage]) -> String {
    let mut lines = Vec::new();
    for msg in older.iter().take(24) {
        let role = match msg.role.as_str() {
            "user" => "用户",
            "assistant" => "助手",
            "tool" => "工具",
            _ => continue,
        };
        let compact: String = msg
            .content
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(110)
            .collect();
        if !compact.is_empty() {
            lines.push(format!("- **{role}**：{compact}"));
        } else if !msg.tool_calls.is_empty() {
            let names: Vec<&str> = msg.tool_calls.iter().map(|c| c.function.name.as_str()).collect();
            lines.push(format!("- **工具调用**：{}", names.join(", ")));
        }
    }
    if older.len() > 24 {
        lines.push(format!("- …（其余 {} 条已省略，详见历史存档）", older.len() - 24));
    }
    lines.join("\n")
}
