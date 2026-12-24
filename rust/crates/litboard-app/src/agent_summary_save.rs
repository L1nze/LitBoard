//! 在线轮次的总结保存位置选择与一次性审批。

#[path = "agent_summary_commit.rs"]
mod commit;
use super::wake_cpui;
use super::agent_turn_start::{PreparedTurn, editable_prompt};
use crate::runner::SharedWaker;
use crate::state::{AppState, DispatchEffects};
use litboard_agent::AgentError;
use litboard_agent::file_tools::summary::{FrozenTextTarget, SummaryIntent, SummarySaveHandler, SummarySaveRequest};
use litboard_ui::research_view::t;
use litboard_ui::AgentApprovalView;
use litboard_ui::ai_state::AgentSaveDestination;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

pub(crate) struct SaveBridge {
    rx: Receiver<SaveMessage>,
    pending: Option<PendingSave>,
}

struct SaveMessage {
    session: String,
    turn: String,
    request: SummarySaveRequest,
    reply: Sender<Result<Value, String>>,
}

struct PendingSave {
    id: String,
    message: SaveMessage,
    target: Option<commit::ApprovedTarget>,
    picker: bool,
}

impl SaveBridge {
    /// 创建本轮独立的保存请求通道。
    pub(crate) fn channel(waker: Option<SharedWaker>, already_saved: bool) -> (Self, SummarySaveHandler) {
        let (tx, rx) = mpsc::channel();
        let submit = Arc::new(move |request, ctx: &litboard_agent::ToolExecutionContext<'_>| {
            if already_saved { return Err(invalid("原回答的总结已保存。需要另存时请单独发起请求。")); }
            let (reply, result) = mpsc::channel();
            let message = SaveMessage { session: ctx.session_id.into(), turn: ctx.turn_id.into(), request, reply };
            tx.send(message).map_err(|_| invalid("保存窗口已关闭"))?;
            wake_cpui(&waker);
            loop {
                ctx.cancel.check()?;
                match result.recv_timeout(Duration::from_millis(50)) {
                    Ok(value) => return value.map_err(invalid),
                    Err(RecvTimeoutError::Timeout) => (),
                    Err(RecvTimeoutError::Disconnected) => return Err(invalid("保存请求已失效")),
                }
            }
        });
        (Self { rx, pending: None }, submit)
    }
}

impl AppState {
    /// 从持久化真人消息和初始选中项冻结保存意图。
    pub(super) fn summary_intent(&self, turn: &PreparedTurn) -> SummaryIntent {
        let request = turn.checkpoint.messages.iter().rev().find(|m| m.role == "user" && m.turn_id.as_deref() == Some(&turn.cfg.turn_id))
            .map(|m| editable_prompt(&turn.checkpoint, m)).unwrap_or_default();
        let focused_paper = (!self.view.agent.muted_context_chips.contains("paper"))
            .then(|| self.view.focused_paper().map(|p| p.id.to_string())).flatten();
        SummaryIntent { request, focused_paper }
    }

    /// 检查保存请求仍属于当前运行的会话与轮次。
    pub(super) fn summary_run_cancel(&self, sid: &str, turn: &str) -> Result<litboard_net::CancelToken, String> {
        let run = self.agent_bridge.active_run.as_ref().filter(|r| r.session_id == sid && r.turn_id == turn)
            .ok_or("保存会话或轮次已失效")?;
        run.cancel.check().map_err(|e| e.to_string())?;
        Ok(run.cancel.clone())
    }

    /// 接收当前轮的保存请求并显示真实候选目标。
    pub(crate) fn poll_summary_save(&mut self) {
        let Some(run) = self.agent_bridge.active_run.as_ref() else { return };
        let Ok(message) = run.save.rx.try_recv() else { return };
        if run.session_id != message.session || run.turn_id != message.turn || run.cancel.is_cancelled() || run.save.pending.is_some() {
            let _ = message.reply.send(Err("保存请求不属于正在执行的轮次".into()));
            return;
        }
        let id = litboard_agent::session_types::generate_session_id();
        match self.prepare_summary_target(&message) {
            Ok(target) => self.show_summary_save(PendingSave { id, message, target, picker: false }),
            Err(err) => { let _ = message.reply.send(Err(err)); }
        }
    }

    /// 展示固定目标或保存位置选择。
    fn show_summary_save(&mut self, pending: PendingSave) {
        let lang = self.view.language;
        let (tool, summary, diff) = if let Some(target) = &pending.target {
            let text = &pending.message.request.text;
            let diff = text.lines().take(3).map(|line| format!("+ {}", line.chars().take(72).collect::<String>())).collect();
            let label = t(lang, "新建文本文件", "Create text file");
            ("edit_file", format!("{label} · {}", target.description(lang)), diff)
        } else {
            let name = &pending.message.request.name;
            let summary = match lang {
                litboard_ui::UiLanguage::ZhCn => format!("将「{name}」保存到哪个文件夹？"),
                litboard_ui::UiLanguage::EnUs => format!("Which folder should hold “{name}”?"),
            };
            ("choose_save_location", summary, Vec::new())
        };
        self.view.agent.status_text = t(lang, "等待用户决定保存位置或批准写入", "Waiting for a destination or write approval").into();
        self.view.agent.pending_approval = Some(AgentApprovalView { id: pending.id.clone(), tool: tool.into(), summary, diff });
        if let Some(run) = &mut self.agent_bridge.active_run { run.save.pending = Some(pending); }
    }

    /// 只接受已经显示的保存位置或原生选择结果。
    pub(crate) fn choose_summary_location(&mut self, id: &str, choice: AgentSaveDestination, fx: &mut DispatchEffects) {
        let Some(mut pending) = self.take_summary_save(id) else { return };
        if pending.target.is_some() || pending.picker != matches!(choice, AgentSaveDestination::Selected(_))
            && !matches!(choice, AgentSaveDestination::Cancel) {
            self.show_summary_save(pending);
            return;
        }
        let name = &pending.message.request.name;
        let target = match choice {
            AgentSaveDestination::Session => FrozenTextTarget::session(&self.agent_store, &pending.message.session, name),
            AgentSaveDestination::Selected(path) => FrozenTextTarget::folder(&path, name, &self.agent_store),
            AgentSaveDestination::Cancel => { deny(pending); return; }
            AgentSaveDestination::Browse => {
                pending.picker = true;
                fx.settings_file_dialog = Some(summary_dialog_key(id));
                if let Some(run) = &mut self.agent_bridge.active_run { run.save.pending = Some(pending); }
                return;
            }
        };
        match target {
            Ok(target) => { pending.target = Some(commit::ApprovedTarget::File(target)); pending.picker = false; self.show_summary_save(pending); }
            Err(error) => { let _ = pending.message.reply.send(Err(error.to_string())); }
        }
    }

    /// 返回等待原生目录选择的请求标识。
    pub(crate) fn summary_picker_id(&self) -> Option<&str> {
        self.agent_bridge.active_run.as_ref()?.save.pending.as_ref().filter(|s| s.picker).map(|s| s.id.as_str())
    }

    /// 仅执行已批准且仍属于当前轮的固定目标。
    pub(crate) fn respond_summary_approval(&mut self, id: &str, approved: bool, fx: &mut DispatchEffects) -> bool {
        let Some(mut pending) = self.take_summary_save(id) else { return false };
        if !approved { deny(pending); return true; }
        let Some(target) = pending.target.take() else { self.show_summary_save(pending); return true; };
        let result = self.commit_summary_save(&pending.message, target);
        fx.toast = Some(match &result {
            Ok(receipt) => receipt["summary"].as_str().unwrap_or("已保存总结").into(),
            Err(error) => error.clone(),
        });
        let _ = pending.message.reply.send(result);
        true
    }

    /// 消费当前轮的唯一审批并清理对应卡片。
    fn take_summary_save(&mut self, id: &str) -> Option<PendingSave> {
        let run = self.agent_bridge.active_run.as_mut()?;
        if !run.save.pending.as_ref().is_some_and(|p| p.id == id && p.message.session == run.session_id && p.message.turn == run.turn_id) {
            return None;
        }
        if self.view.agent.pending_approval.as_ref().is_some_and(|a| a.id == id) { self.view.agent.pending_approval = None; }
        run.save.pending.take()
    }
}

/// 在最终持久化前补足精读保存询问。
pub(super) fn complete_summary(intent: &SummaryIntent, mut result: super::WorkerCompletion) -> super::WorkerCompletion {
    if let Ok(outcome) = &mut result.1 { intent.add_save_offer(outcome); }
    result
}

/// 按请求生成原生选框的独立结果键。
pub(crate) fn summary_dialog_key(id: &str) -> String { format!("agent-summary-folder-{id}") }

/// 发送无副作用的取消回执。
fn deny(pending: PendingSave) {
    let _ = pending.message.reply.send(Ok(json!({"ok":false,"saved":false,"denied":true,"summary":"用户取消了保存"})));
}

/// 构造保存失败错误。
fn invalid(reason: impl Into<String>) -> AgentError { AgentError::InvalidInput(reason.into()) }
