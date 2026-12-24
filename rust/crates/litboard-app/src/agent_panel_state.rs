//! 会话面板投影与会话本地状态恢复。
use crate::research_bridge::project_plan_to_view;
use crate::state::AppState;
use super::agent_message_actions::open_agent_document;
use crate::tools_bridge::{describe_agent_attachment, sync_agent_panel, sync_agent_panel_with};
use litboard_agent::SessionDocument;
use litboard_agent::plan::restore_session_plan;
use litboard_ui::AgentPanelState;

impl AppState {
    /// 复核持久计划后继续最先就绪的步骤。
    pub(crate) fn resume_research_plan(&mut self, fx: &mut crate::state::DispatchEffects) {
        if self.agent_bridge.is_running() { return; }
        let Some(sid) = self.view.agent.active_session_id.clone() else { return };
        self.refresh_agent_panel(Some(&sid));
        let Some(step) = self.view.agent.plan.as_ref().and_then(|plan| plan.next_step()) else {
            fx.toast = Some("没有依赖已就绪的步骤，请先核对受阻事项".into());
            return;
        };
        let prompt = format!("请读取当前调研计划并继续未完成步骤 {}。先核对已有回执和附件，避免重复执行已完成的操作。", step.id);
        self.start_agent_turn(&prompt, fx);
    }

    /// 运行中的审批和流式状态只能留在对应会话。
    pub(crate) fn refresh_agent_panel(&mut self, active_id: Option<&str>) {
        if let Some(run) = &self.agent_bridge.active_run {
            if active_id.is_some_and(|id| id != run.session_id) {
                self.view.agent.status_text = "请先停止生成，再切换会话".into();
            }
            let panel = sync_agent_panel(&self.agent_store, self.permission_mode, Some(&run.session_id));
            self.view.agent.sessions = panel.sessions;
            return;
        }
        let (mut panel, doc) = sync_agent_panel_with(&self.agent_store, self.permission_mode, active_id, |id| {
            open_agent_document(&self.agent_store, id)
        });
        self.restore_panel_session(&mut panel, doc.as_ref());
        self.update_message_targets(&mut panel, doc);
        panel.show_suggestions = self.settings.show_suggestions;
        self.agent_bridge.provider.sync_to_view(&mut panel);
        self.view.agent = panel;
        self.sync_advanced_notes();
    }

    /// 仅保留属于当前会话的草稿及计划。
    fn restore_panel_session(&mut self, panel: &mut AgentPanelState, doc: Option<&SessionDocument>) {
        if panel.active_session_id != self.view.agent.active_session_id {
            self.swap_session_draft(panel);
        } else {
            preserve_current_session(&mut self.view.agent, panel);
            panel.semantic_next = self.view.agent.semantic_next;
        }
        let prev = &self.view.agent;
        panel.pending_attachments = self.pending_agent_files.iter().map(|p| describe_agent_attachment(p)).collect();
        panel.plan = doc.and_then(|doc| restore_session_plan(&self.agent_store, &doc.id, &doc.messages))
            .map(|plan| project_plan_to_view(&plan));
        if panel.plan.is_none() && doc.is_some_and(|doc| doc.messages.first().is_some_and(|msg| {
            msg.content.starts_with("### 上下文压缩摘要\n")
        })) {
            panel.status_text = "如有旧调研计划，请先核对归档及工具回执，再继续。".into();
        }
        panel.history_open = prev.history_open;
        panel.history_filter = prev.history_filter.clone();
        (panel.muted_context_chips, panel.notes_extra) = (prev.muted_context_chips.clone(), prev.notes_extra.clone());
    }

    /// 保留本次未发送的输入与附件队列，避免串入另一会话。
    fn swap_session_draft(&mut self, panel: &mut AgentPanelState) {
        let text = std::mem::take(&mut self.view.agent.draft_input);
        let files = std::mem::take(&mut self.pending_agent_files);
        if let Some(id) = &self.view.agent.active_session_id
            && (!text.is_empty() || !files.is_empty())
        {
            self.agent_bridge.session_drafts.insert(id.clone(), super::SessionDraft { text, files });
        }
        if let Some(draft) = panel.active_session_id.as_ref()
            .and_then(|id| self.agent_bridge.session_drafts.remove(id))
        {
            panel.draft_input = draft.text;
            self.pending_agent_files = draft.files;
        }
    }

    /// 删除其他会话时保留当前输入和生成状态。
    pub(crate) fn refresh_after_deletion(&mut self, ids: &[String]) {
        self.agent_bridge.session_drafts.retain(|id, _| !ids.contains(id));
        let panel = &mut self.view.agent;
        if panel.active_session_id.as_ref().is_some_and(|id| ids.contains(id)) {
            self.pending_agent_files.clear();
            panel.draft_input.clear();
            panel.plan = None;
            panel.latest_graph_summary = None;
            panel.pending_steering.clear();
            (panel.prompt_tokens, panel.completion_tokens, panel.total_tokens) = (0, 0, 0);
            self.refresh_agent_panel(None);
        } else {
            panel.sessions.retain(|s| !ids.contains(&s.id));
        }
    }
}

/// 刷新同一会话时保留尚未提交的界面状态。
fn preserve_current_session(prev: &mut AgentPanelState, panel: &mut AgentPanelState) {
    panel.message_scroll = std::mem::take(&mut prev.message_scroll);
    panel.draft_input = std::mem::take(&mut prev.draft_input);
    (panel.prompt_tokens, panel.completion_tokens, panel.total_tokens) =
        (prev.prompt_tokens, prev.completion_tokens, prev.total_tokens);
    panel.plan_expanded = prev.plan_expanded;
    panel.latest_graph_summary = prev.latest_graph_summary.clone();
    panel.pending_steering = std::mem::take(&mut prev.pending_steering);
}
