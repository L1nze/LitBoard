//! 会话起轮、历史消息重发及附件归属。

use super::{AppState, AgentRuntimeConfig, ChatMessage, MessageMedia, compose_user_body, encode_image_media};
use crate::tools_bridge::persist_agent_attachment;
use litboard_agent::{CheckpointManager, CheckpointPhase, SessionAttachment, SessionDocument, estimate_messages_tokens};
use litboard_agent::session_types::user_turn_indices;
use std::fs::File;
use std::sync::Arc;

pub(super) struct PreparedTurn {
    pub cfg: AgentRuntimeConfig,
    pub history: Vec<ChatMessage>,
    pub checkpoint: SessionDocument,
    pub run_lock: Arc<File>,
    pub historical_retry: bool,
    pub summary_already_saved: bool,
}

pub(super) enum Revision {
    Edit(String),
    Regenerate,
    Retry,
}

/// 只有错误重试限制工具，已有回执时还要续接。
enum TurnMode {
    Fresh,
    RegenerateSavedSummary,
    Retry { resume: bool },
}

impl AppState {
    /// 保存用户提问与附件归属后才请求模型。
    pub(super) fn begin_turn(&mut self, sid: &str, prompt: &str) -> Result<Option<PreparedTurn>, String> {
        let run_lock = self.agent_store.try_run_lock(sid).map_err(|e| e.to_string())?;
        let mut doc = CheckpointManager::new(self.agent_store.clone()).recover_locked(sid)
            .map_err(|e| e.to_string())?.document;
        let cfg = self.build_runtime_config(sid);
        if self.agent_bridge.provider.is_ready() {
            doc = self.maybe_compact_before_turn(doc, &cfg, prompt)?;
        }
        let attachments = self.persist_turn_files(sid);
        let notes = attachments.iter().map(attachment_note).collect::<Vec<_>>();
        let mut next = doc.clone();
        let turn_id = Some(cfg.turn_id.clone());
        next.messages.push(ChatMessage { role: "user".into(), content: compose_user_body(prompt, &notes), turn_id: turn_id.clone(), ..Default::default() });
        if !attachments.is_empty() {
            next.turn_attachments.insert(cfg.turn_id.clone(), attachments.into_iter().map(|a| a.id).collect());
        }
        if !self.agent_bridge.provider.is_ready() {
            let p = &self.agent_bridge.provider;
            let content = format!("尚未配置 **{}**（`{}`）的 API Key。请打开设置填入密钥，或切换至本机 Ollama。", p.display_provider(), p.model);
            next.messages.push(ChatMessage { role: "error".into(), content, turn_id, ..Default::default() });
            self.agent_store.commit_if_unchanged(&doc, next).map_err(|e| e.to_string())?;
            return Ok(None);
        }
        self.prepare_turn(&doc, next, cfg, run_lock, TurnMode::Fresh).map(Some)
    }

    /// 保存选择的附件并反馈超限或读取失败。
    fn persist_turn_files(&mut self, sid: &str) -> Vec<SessionAttachment> {
        let files = std::mem::take(&mut self.pending_agent_files);
        let mut saved = Vec::new();
        for path in files {
            if let Some(attachment) = persist_agent_attachment(&self.agent_store, sid, &path) { saved.push(attachment); }
            else {
                let file = path.file_name().and_then(|name| name.to_str()).unwrap_or("附件");
                self.push_issue("warning", format!("未能保存附件 {file}。请确认文件可读取，图片不超过 8 MiB，参考文档不超过 20 MiB。"));
            }
        }
        saved
    }

    /// 接近设置阈值时归档并压缩旧轮次。
    fn maybe_compact_before_turn(&mut self, doc: SessionDocument, cfg: &AgentRuntimeConfig, prompt: &str) -> Result<SessionDocument, String> {
        let input = cfg.budget.context_tokens.saturating_sub(u64::from(cfg.budget.max_output_tokens) + 1000).max(1000);
        let tokens = estimate_messages_tokens(&doc.messages) + litboard_agent::budget::estimate_tokens(prompt);
        if !self.settings.auto_compact || tokens < input * 4 / 5 { return Ok(doc); }
        match litboard_agent::compact::compact_locked(&self.agent_store, &doc, 2) {
            Ok(None) => return Ok(doc),
            Ok(Some(_)) => {},
            Err(err) => self.push_issue("warning", format!("自动压缩失败，本轮按请求预算裁剪：{err}")),
        }
        self.agent_store.read(&doc.id).map_err(|e| e.to_string())
    }

    /// 指定轮次重发，放弃过期的编辑目标。
    pub(super) fn restart_saved_turn(&mut self, expected: &SessionDocument, index: usize, revision: Revision) -> Result<(), String> {
        if !self.agent_bridge.provider.is_ready() { return Err("未配置 API Key，请先配置服务商".into()); }
        let sid = &expected.id;
        let run_lock = self.agent_store.try_run_lock(sid).map_err(|e| e.to_string())?;
        let original = expected.messages.get(index).filter(|m| m.role == "user").ok_or("找不到该轮的用户消息")?;
        let cfg = self.build_runtime_config(sid);
        let (next, mode) = build_revision(expected, cfg.turn_id.as_str(), index, original, revision);
        let turn = self.prepare_turn(expected, next, cfg, run_lock, mode)?;
        self.view.agent.pending_steering.clear();
        self.view.agent.message_actions.edit = None;
        self.launch_prepared_turn(turn);
        Ok(())
    }

    /// 先持久化会话，再按模型能力加载图片。
    fn prepare_turn(&self, doc: &SessionDocument, mut next: SessionDocument, mut cfg: AgentRuntimeConfig, run_lock: File, mode: TurnMode) -> Result<PreparedTurn, String> {
        next.model.clone_from(&cfg.model);
        let historical_retry = matches!(mode, TurnMode::Retry { .. });
        if historical_retry { cfg.system_prompt.push_str(" 本轮为历史回复重试，仅使用本地只读工具。"); }
        let vision = litboard_agent::protocol::supports_vision(&cfg.model);
        if !vision { cfg.system_prompt.push_str(" 当前模型无法视觉阅读图片和 PDF 截图。需要查看图像时，请明确说明并提示切换视觉模型，或使用可提取正文。"); }
        let checkpoint = CheckpointManager::new(self.agent_store.clone())
            .commit_checked(doc, &cfg.turn_id, CheckpointPhase::TurnStart, next).map_err(|e| e.to_string())?;
        let mut history = checkpoint.messages.clone();
        if let Some(index) = user_turn_indices(&history).last() {
            history[index].media = if vision { self.turn_images(&checkpoint, &history[index]) } else { Vec::new() };
        }
        if matches!(mode, TurnMode::Retry { resume: true }) {
            history.push(ChatMessage { role: "user".into(), turn_id: Some(cfg.turn_id.clone()), content: "请从已保存的回复和工具结果继续。已执行的操作无需重复；结果未确认的写入请提示用户核对。".into(), ..Default::default() });
        }
        self.enrich_history_with_context(&mut history);
        let summary_already_saved = matches!(mode, TurnMode::RegenerateSavedSummary);
        Ok(PreparedTurn { cfg, history, checkpoint, run_lock: Arc::new(run_lock), historical_retry, summary_already_saved })
    }

    /// 只读取当前轮已登记且归属匹配的图片。
    fn turn_images(&self, doc: &SessionDocument, user: &ChatMessage) -> Vec<MessageMedia> {
        let Some(ids) = user.turn_id.as_ref().and_then(|id| doc.turn_attachments.get(id)) else { return user.media.clone() };
        ids.iter().filter_map(|id| {
            let (record, path) = self.agent_store.registered_attachment(&doc.id, id).ok()?;
            (record.id == *id && record.mime.starts_with("image/")).then(|| encode_image_media(&path)).flatten()
        }).collect()
    }
}

/// 识别原回答中已由宿主保存的总结。
fn saved_summary(message: &ChatMessage) -> bool {
    message.role == "tool" && message.name.as_deref() == Some("edit_file")
        && serde_json::from_str::<serde_json::Value>(&message.content)
            .is_ok_and(|value| value["saved"] == true && value["ok"] != false)
}

/// 形成新轮，错误重试沿用已保存的回执。
fn build_revision(doc: &SessionDocument, turn_id: &str, index: usize, original: &ChatMessage, revision: Revision) -> (SessionDocument, TurnMode) {
    let mut next = doc.clone();
    let end = user_turn_indices(&doc.messages).find(|&next| next > index).unwrap_or(doc.messages.len());
    let prior = &doc.messages[index + 1..end];
    let mode = match revision {
        Revision::Regenerate if prior.iter().any(saved_summary) => TurnMode::RegenerateSavedSummary,
        Revision::Edit(_) | Revision::Regenerate => TurnMode::Fresh,
        Revision::Retry => TurnMode::Retry {
            resume: prior.iter().any(|m| matches!(m.role.as_str(), "assistant" | "tool")),
        },
    };
    if next.edit_history.len() >= 20 { next.edit_history.remove(0); }
    next.edit_history.push(doc.messages[index..].to_vec());
    next.messages.truncate(if matches!(mode, TurnMode::Retry { resume: true }) { end } else { index + 1 });
    let notes = turn_attachment_notes(doc, original);
    let user = &mut next.messages[index];
    if let Revision::Edit(text) = revision { user.content = compose_user_body(&text, &notes); }
    if let Some(ids) = original.turn_id.as_ref().and_then(|id| doc.turn_attachments.get(id)) {
        next.turn_attachments.insert(turn_id.to_owned(), ids.clone());
    }
    for message in &mut next.messages[index..] { message.turn_id = Some(turn_id.to_owned()); }
    next.messages.retain(|m| m.turn_id.as_deref() != Some(turn_id) || m.role != "error");
    (next, mode)
}

/// 从原文剥离宿主追加的附件说明。
pub(super) fn editable_prompt(doc: &SessionDocument, message: &ChatMessage) -> String {
    let notes = turn_attachment_notes(doc, message).join("\n");
    if notes.is_empty() { return message.content.clone(); }
    message.content.strip_suffix(&format!("\n{notes}")).unwrap_or(&message.content).to_owned()
}

/// 查找该用户轮次拥有的附件说明。
fn turn_attachment_notes(doc: &SessionDocument, message: &ChatMessage) -> Vec<String> {
    let Some(ids) = message.turn_id.as_ref().and_then(|id| doc.turn_attachments.get(id)) else { return Vec::new() };
    ids.iter().filter_map(|id| doc.attachments.iter().find(|a| a.id == *id)).map(attachment_note).collect()
}

/// 保持用户消息的附件说明格式。
fn attachment_note(att: &SessionAttachment) -> String {
    format!("- `[{label}]` **{name}** (`{size} B`)", label = att.label, name = att.name, size = att.size)
}
