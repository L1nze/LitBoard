//! 渲染全宽多行输入和紧凑的发送工具栏。

use crate::ai_state::AgentAction;
use crate::state::{UiAction, UiViewState};
use cpui::{IconName, Key, Shortcut, Ui};

const SEND_KEY: &str = if cfg!(target_os = "macos") { "⌘+Enter" } else { "Ctrl+Enter" };

/// 渲染输入并处理发送、排队和停止。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let keyboard_send = render_input(ui, state);
    let streaming = state.agent.is_streaming;
    let has_text = !state.agent.draft_input.trim().is_empty();
    let can_send = if streaming { state.settings.allow_steering && has_text }
        else { has_text || !state.agent.pending_attachments.is_empty() };
    let narrow = ui.available_width() < 315.0;
    if narrow {
        ui.row().w_fill().gap(3).items_center().children(|ui| render_tools(ui, state, actions));
    }
    ui.row().w_fill().gap(3).items_center().children(|ui| {
        if !narrow { render_tools(ui, state, actions); }
        render_permission(ui, state, actions);
        ui.spacer();
        ui.text(format_token_count(state.agent.total_tokens)).text_sm().muted();
        let clicked = render_actions(ui, streaming, can_send, actions);
        if can_send && (clicked || keyboard_send) {
            let draft = std::mem::take(&mut state.agent.draft_input);
            let text = draft.trim().to_owned();
            let action = if streaming { UiAction::Agent(AgentAction::EnqueueSteering(text)) }
                else { UiAction::SendAgentPrompt(text) };
            actions.push(action);
        }
    });
}

/// 渲染文本区并识别带修饰键的发送。
fn render_input(ui: &mut Ui<'_>, state: &mut UiViewState) -> bool {
    let placeholder = match (state.agent.is_streaming, state.settings.allow_steering) {
        (true, false) => "排队已关闭，可先起草下一条消息".into(),
        (true, true) => format!("输入补充要求 · {SEND_KEY} 排队"),
        _ => format!("向 AI 提问 · {SEND_KEY} 发送"),
    };
    let enter = ui.input().preedit.is_empty()
        && ui.input().shortcuts.contains(&Shortcut::command(Key::Enter));
    let input = ui.textarea(&mut state.agent.draft_input).multiline(4).max_rows(6)
        .placeholder(placeholder).w_fill().unframed();
    let response = if enter { input.read_only().response() } else { input.response() };
    if enter && response.focused() {
        ui.take_key(Key::Enter);
        return true;
    }
    false
}

/// 渲染附件、模型和辅助控件。
fn render_tools(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if ui.button("附件").icon(IconName::Paperclip).icon_only().ghost().small().tooltip("上传图片/TXT/MD/PDF").clicked() {
        actions.push(UiAction::RequestAgentAttachmentDialog);
    }
    let model = if state.agent.model_name.is_empty() { "模型" } else { &state.agent.model_name };
    let mut short: String = model.chars().take(5).collect();
    if short.len() < model.len() { short.push('…'); }
    let model_hint = format!("{model} · 推理强度 {}", state.agent.reasoning_effort.label());
    if ui.button(format!("{short} ▾")).ghost().small().tooltip(model_hint).clicked() {
        state.agent.provider_picker_open = !state.agent.provider_picker_open;
    }
    if ui.button("向量索引").icon(IconName::Layers).icon_only().ghost().small().tooltip("配置和构建向量索引").clicked() {
        state.integrations.embedding_open = true;
    }
    if ui.button("压缩").icon(IconName::Layers).icon_only().ghost().small().tooltip("压缩上下文（原文保留在历史存档）").clicked() {
        actions.push(UiAction::Agent(AgentAction::CompactContext));
    }
}

/// 渲染可切换的权限按钮。
fn render_permission(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let permission = state.agent.permission_mode.trim_start_matches("权限：").trim_start_matches("权限:");
    if ui.button(permission).outline().small().clicked() {
        actions.push(UiAction::CycleAgentPermissionMode);
    }
}

/// 将发送操作放在工具栏最右侧。
fn render_actions(ui: &mut Ui<'_>, streaming: bool, can_send: bool, actions: &mut Vec<UiAction>) -> bool {
    if !streaming {
        return ui.button("发送").icon(IconName::Send).icon_only().primary().small()
            .disabled(!can_send).tooltip(format!("发送消息 · {SEND_KEY}")).clicked();
    }
    let queued = ui.button("加入队列").icon(IconName::Plus).icon_only().outline().small()
        .disabled(!can_send).tooltip(format!("加入排队 · {SEND_KEY}")).clicked();
    if ui.button("停止").icon(IconName::Stop).icon_only().danger().small().tooltip("停止生成").clicked() {
        actions.push(UiAction::Agent(AgentAction::StopGeneration));
    }
    queued
}

/// 格式化工具栏令牌用量。
fn format_token_count(total: u64) -> String {
    if total >= 1000 { format!("{:.1}k tok", total as f64 / 1000.0) }
    else { format!("{total} tok") }
}
