//! 历史会话分叉、压缩及回收站动作。
use crate::state::{AppState, DispatchEffects};
use litboard_agent::{AgentError, CheckpointManager, SessionDocument, compact_session_with_archive};

impl AppState {
    /// 仅在后台生成结束后压缩会话。
    pub(super) fn compact_active_agent_session(&mut self, fx: &mut DispatchEffects) {
        if self.agent_bridge.is_running() {
            fx.toast = Some("请先停止生成，再压缩上下文".into());
            return;
        }
        let Some(sid) = self.view.agent.active_session_id.clone() else { return };
        match compact_session_with_archive(&self.agent_store, &sid, 4) {
            Ok(Some((_, res))) => {
                self.view.agent.total_tokens = res.after_tokens;
                self.refresh_agent_panel(Some(&sid));
                fx.toast = Some(format!("已压缩上下文：{} → {} tok（原文已存档）", res.before_tokens, res.after_tokens));
            }
            Ok(None) => fx.toast = Some("当前对话较短，无需压缩".into()),
            Err(err) => fx.toast = Some(format!("上下文压缩失败：{err}")),
        }
    }

    /// 批量删除历史会话并刷新面板。
    pub(super) fn delete_agent_sessions(&mut self, ids: &[String], fx: &mut DispatchEffects) {
        if self.agent_bridge.running_in(ids) {
            fx.toast = Some("请先停止生成，再删除该会话".into());
            return;
        }
        let _locks = match self.lock_sessions_for_deletion(ids) {
            Ok(locks) => locks,
            Err(err) => { fx.toast = Some(format!("删除会话失败：{err}")); return; }
        };
        match self.agent_store.delete_many(ids) {
            Ok(n) if n > 0 => self.refresh_after_deletion(ids),
            Ok(_) => fx.toast = Some("未找到要删除的会话".into()),
            Err(err) => fx.toast = Some(format!("删除会话失败：{err}")),
        }
    }

    /// 锁定批量删除的现有会话。
    fn lock_sessions_for_deletion(&self, ids: &[String]) -> Result<Vec<std::fs::File>, AgentError> {
        let ids = ids.iter().collect::<std::collections::BTreeSet<_>>();
        let mut locks = Vec::new();
        for id in ids {
            match self.agent_store.try_run_lock(id) {
                Ok(lock) => locks.push(lock),
                Err(AgentError::NotFound(_)) => {},
                Err(err) => return Err(err),
            }
        }
        Ok(locks)
    }

    /// 重命名时避免与后台检查点竞争。
    pub(super) fn rename_agent_session(&mut self, sid: &str, new_title: &str, fx: &mut DispatchEffects) {
        if self.agent_bridge.running_in(&[sid.to_owned()]) {
            fx.toast = Some("请先停止生成，再重命名该会话".into());
            return;
        }
        let trimmed = new_title.trim();
        if trimmed.is_empty() { return; }
        let _lock = match self.agent_store.try_run_lock(sid) {
            Ok(lock) => lock,
            Err(err) => { fx.toast = Some(format!("重命名失败：{err}")); return; }
        };
        let result = self.agent_store.rename(sid, trimmed);
        drop(_lock);
        match result {
            Ok(entry) => {
                let keep = self.view.agent.active_session_id.clone();
                self.refresh_agent_panel(keep.as_deref());
                fx.toast = Some(format!("已重命名为「{}」", entry.title));
            }
            Err(err) => fx.toast = Some(format!("重命名失败：{err}")),
        }
    }

    /// 从完整历史创建独立会话。
    pub(super) fn fork_agent_session_full(&mut self, sid: &str, fx: &mut DispatchEffects) {
        self.fork_agent_session(sid, None, "分支", fx);
    }

    /// 按当前面板的真实下标分叉。
    pub(super) fn fork_agent_session_at(&mut self, msg_idx: usize, fx: &mut DispatchEffects) {
        let target = self.panel_agent_document().zip(self.view.agent.message_actions.indices.get(msg_idx).copied().flatten());
        if let Some((doc, index)) = target {
            self.fork_agent_message(&doc.clone(), index, fx);
        } else { fx.toast = Some("无法定位可分叉的消息".into()); }
    }

    /// 从通过校验的消息快照分叉。
    pub(crate) fn fork_agent_message(&mut self, doc: &SessionDocument, index: usize, fx: &mut DispatchEffects) {
        if doc.messages.get(index).is_some_and(|m| matches!(m.role.as_str(), "user" | "assistant")) {
            self.fork_agent_session(&doc.id, Some((doc, index)), "分叉", fx);
        }
    }

    /// 获取运行锁后提交分支并切换。
    fn fork_agent_session(&mut self, sid: &str, target: Option<(&SessionDocument, usize)>, suffix: &str, fx: &mut DispatchEffects) {
        if self.agent_bridge.is_running() {
            fx.toast = Some("请先停止生成，再创建分支".into());
            return;
        }
        let result = self.fork_session_locked(sid, target, suffix);
        match result {
            Ok(entry) => {
                self.refresh_agent_panel(Some(&entry.id));
                fx.toast = Some(format!("已创建分支会话「{}」", entry.title));
            }
            Err(err) => fx.toast = Some(format!("创建分支失败：{err}")),
        }
    }

    /// 使用来源快照校验分叉位置。
    fn fork_session_locked(&self, sid: &str, target: Option<(&SessionDocument, usize)>, suffix: &str) -> Result<litboard_agent::SessionIndexEntry, AgentError> {
        let _lock = self.agent_store.try_run_lock(sid)?;
        let (doc, index) = match target {
            Some((doc, index)) => (doc.clone(), Some(index)),
            None => (CheckpointManager::new(self.agent_store.clone()).recover_locked(sid)?.document, None),
        };
        let title = format!("{} ({suffix})", doc.title);
        self.agent_store.fork_if_unchanged(&doc, Some(&title), index).map(|(entry, _)| entry)
    }
}
