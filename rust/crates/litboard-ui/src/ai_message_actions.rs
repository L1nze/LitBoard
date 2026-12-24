//! 消息气泡操作及行内编辑草稿。

use crate::state::UiAction;
use crate::theme::UiPalette;
use cpui::Ui;
use super::{AgentAction, AgentMessageView, AgentPanelState};

/// 编辑目标绑定会话、显示版本和原始下标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMessageKey {
    /// 会话的稳定身份。
    pub session_id: String,
    /// 显示快照的本地版本。
    pub revision: u64,
    /// 磁盘消息的真实下标。
    pub index: usize,
}

/// 历史消息支持的用户动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentMessageAction {
    /// 复制显示的正文。
    Copy(String),
    /// 打开用户消息的编辑框。
    BeginEdit(AgentMessageKey),
    /// 修改原提问并重新发送。
    Resend(AgentMessageKey, String),
    /// 重新生成所选助手回复。
    Regenerate(AgentMessageKey),
    /// 重试所选错误对应的轮次。
    Retry(AgentMessageKey),
    /// 按显示版本从此消息分叉。
    Fork(AgentMessageKey),
}

/// 单个行内编辑框使用的草稿。
#[derive(Debug, Clone)]
pub struct AgentMessageEdit {
    /// 目标消息身份。
    pub key: AgentMessageKey,
    /// 用户正在修改的正文。
    pub text: String,
}

/// 消息区可交互内容的显示快照。
#[derive(Debug, Default, Clone)]
pub struct AgentMessageActions {
    /// 当前显示版本。
    pub revision: u64,
    /// 各气泡对应的真实消息下标。
    pub indices: Vec<Option<usize>>,
    /// 当前行内编辑内容。
    pub edit: Option<AgentMessageEdit>,
}

/// 按消息类型显示可执行操作。
pub(crate) fn render_buttons(ui: &mut Ui<'_>, panel: &AgentPanelState, bubble: usize, message: &AgentMessageView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if matches!(message.role.as_str(), "user" | "assistant") && !message.content.is_empty()
        && ui.button(palette.t("复制", "Copy")).ghost().small().clicked()
    {
        push(actions, AgentMessageAction::Copy(message.content.clone()));
    }
    let Some(key) = key_for_bubble(panel, bubble) else { return };
    let (button, action) = match message.role.as_str() {
        "user" => (palette.t("编辑", "Edit"), AgentMessageAction::BeginEdit(key)),
        "assistant" => (palette.t("重新生成", "Regenerate"), AgentMessageAction::Regenerate(key)),
        "error" => (palette.t("重试", "Retry"), AgentMessageAction::Retry(key)),
        _ => return,
    };
    if ui.button(button).ghost().small().disabled(panel.is_streaming).clicked() { push(actions, action); }
}

/// 从快照构造真实下标动作。
pub(crate) fn key_for_bubble(panel: &AgentPanelState, bubble: usize) -> Option<AgentMessageKey> {
    Some(AgentMessageKey {
        session_id: panel.active_session_id.clone()?, revision: panel.message_actions.revision,
        index: panel.message_actions.indices.get(bubble).copied().flatten()?,
    })
}

/// 在对应气泡内编辑并提交正文。
pub(crate) fn render_edit(ui: &mut Ui<'_>, panel: &mut AgentPanelState, bubble: usize, palette: &UiPalette, actions: &mut Vec<UiAction>) -> bool {
    let key = key_for_bubble(panel, bubble);
    let Some(edit) = panel.message_actions.edit.as_mut().filter(|edit| Some(&edit.key) == key.as_ref()) else { return false };
    let mut cancel = false;
    let input = ui.textarea(&mut edit.text).w_fill().multiline(4).response();
    panel.editor_focused |= input.focused();
    ui.row().gap(4).children(|ui| {
        if ui.button(palette.t("取消", "Cancel")).ghost().small().clicked() { cancel = true; }
        if ui.button(palette.t("重新发送", "Resend")).primary().small().disabled(edit.text.trim().is_empty() || panel.is_streaming).clicked() {
            push(actions, AgentMessageAction::Resend(edit.key.clone(), edit.text.clone()));
        }
    });
    if cancel { panel.message_actions.edit = None; }
    true
}

/// 把气泡操作交给应用分发。
fn push(actions: &mut Vec<UiAction>, action: AgentMessageAction) {
    actions.push(UiAction::Agent(AgentAction::Message(action)));
}
