//! 将气泡动作绑定到当前会话快照。

use super::{AppState, DispatchEffects};
use super::agent_turn_start::{Revision, editable_prompt};
use litboard_agent::{CheckpointManager, SessionDocument};
use litboard_agent::session_types::{user_turn_for_message, user_turn_indices};
use litboard_ui::ai_state::{AgentMessageAction, AgentMessageEdit, AgentMessageKey};

impl AppState {
    /// 分发已绑定的历史气泡动作。
    pub(crate) fn handle_agent_message_action(&mut self, action: AgentMessageAction, fx: &mut DispatchEffects) {
        let (key, role, revision) = match action {
            AgentMessageAction::Copy(text) => { self.copy_text_effect("clipboard:write-text", text, fx); return; }
            AgentMessageAction::BeginEdit(key) => (key, "user", None),
            AgentMessageAction::Resend(key, text) => {
                if text.trim().is_empty() { return; }
                if self.view.agent.message_actions.edit.as_ref().is_none_or(|edit| edit.key != key) { return; }
                (key, "user", Some(Revision::Edit(text.trim().to_owned())))
            }
            AgentMessageAction::Regenerate(key) => (key, "assistant", Some(Revision::Regenerate)),
            AgentMessageAction::Retry(key) => (key, "error", Some(Revision::Retry)),
            AgentMessageAction::Fork(key) => {
                match self.message_action_document(&key) {
                    Ok(doc) => self.fork_agent_message(&doc.clone(), key.index, fx),
                    Err(err) => fx.toast = Some(err),
                }
                return;
            }
        };
        if let Err(err) = self.apply_message_action(&key, role, revision) { fx.toast = Some(err); }
    }

    /// 核对快照后定位对应的真实用户轮次。
    fn apply_message_action(&mut self, key: &AgentMessageKey, role: &str, revision: Option<Revision>) -> Result<(), String> {
        if self.agent_bridge.is_running() { return Err("请先停止生成".into()); }
        let doc = self.message_action_document(key)?.clone();
        let message = doc.messages.get(key.index).filter(|m| m.role == role).ok_or("无法定位消息")?;
        if let Some(revision) = revision {
            let user = user_turn_for_message(&doc.messages, key.index).ok_or("找不到该轮的用户消息")?;
            if let Err(err) = self.restart_saved_turn(&doc, user, revision) {
                self.refresh_agent_panel(Some(&doc.id));
                return Err(err);
            }
        } else {
            self.view.agent.message_actions.edit = Some(AgentMessageEdit { key: key.clone(), text: editable_prompt(&doc, message) });
        }
        Ok(())
    }

    /// 只接受当前视图投影过的消息身份。
    fn message_action_document(&self, key: &AgentMessageKey) -> Result<&SessionDocument, String> {
        self.panel_agent_document().filter(|doc| doc.id == key.session_id
            && key.revision == self.view.agent.message_actions.revision
            && self.view.agent.message_actions.indices.contains(&Some(key.index)))
            .ok_or_else(|| "会话已更改，请刷新后再操作".into())
    }

    /// 返回当前气泡对应的来源快照。
    pub(crate) fn panel_agent_document(&self) -> Option<&SessionDocument> {
        self.agent_bridge.panel_document.as_ref().filter(|doc| self.view.agent.active_session_id.as_deref() == Some(doc.id.as_str()))
    }

    /// 为同一份磁盘快照准备气泡下标。
    pub(super) fn update_message_targets(&mut self, panel: &mut litboard_ui::AgentPanelState, doc: Option<SessionDocument>) {
        if self.agent_bridge.panel_document == doc {
            panel.message_actions = std::mem::take(&mut self.view.agent.message_actions);
        } else {
            panel.message_actions.revision = self.next_seq();
            if let Some(doc) = &doc { panel.message_actions.indices = project_indices(doc); }
        }
        self.agent_bridge.panel_document = doc;
    }
}

/// 打开会话时恢复异常中断，再投影历史。
pub(super) fn open_agent_document(store: &litboard_agent::SessionStore, sid: &str) -> Result<SessionDocument, String> {
    match CheckpointManager::new(store.clone()).load_and_recover(sid) {
        Ok(report) => Ok(report.document),
        Err(litboard_agent::AgentError::SessionBusy(_)) => store.read(sid).map_err(|e| e.to_string()),
        Err(err) => Err(err.to_string()),
    }
}

/// 对齐气泡合并规则并记录真实消息下标。
fn project_indices(doc: &SessionDocument) -> Vec<Option<usize>> {
    let mut indices = Vec::new();
    let mut previous = "";
    let mut has_user = false;
    let mut users = user_turn_indices(&doc.messages).peekable();
    for (index, message) in doc.messages.iter().enumerate() {
        let role = message.role.as_str();
        if matches!(role, "tool" | "system") { continue; }
        let user = users.next_if_eq(&index).is_some();
        has_user |= user;
        let target = (user || matches!(role, "assistant") || has_user && role == "error")
            && !message.content.starts_with("### 上下文压缩摘要");
        if role == "assistant" && previous == role {
            if target && let Some(last) = indices.last_mut() { *last = Some(index); }
        } else { indices.push(target.then_some(index)); }
        previous = role;
    }
    indices
}
