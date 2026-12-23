//! 渲染助手输入框、发送工具栏与常驻的权限和推理强度按钮。

use crate::research_view::t;
use crate::ai_state::AgentAction;
use crate::state::{UiAction, UiViewState};
use cpui::{IconName, Key, Shortcut, Ui};

/// 渲染输入并处理发送、排队和停止。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let keyboard_send = render_input(ui, state);
    let streaming = state.agent.is_streaming;
    let has_text = !state.agent.draft_input.trim().is_empty();
    let can_send = if streaming { state.settings.allow_steering && has_text }
        else { has_text || !state.agent.pending_attachments.is_empty() };
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        render_tools(ui, state, actions);
        ui.spacer();
        let clicked = render_actions(ui, state.language, streaming, can_send, actions);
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
    let lang = state.language;
    let placeholder = match (state.agent.is_streaming, state.settings.allow_steering) {
        (true, false) => t(lang, "排队已关闭，可先起草下一条消息", "Queue disabled · Draft your next message"),
        (true, true) => t(lang, "输入补充要求 · Enter 排队", "Enter to queue · Shift+Enter for a new line"),
        _ => t(lang, "向 AI 提问 · Shift+Enter 换行", "Enter to send · Shift+Enter for a new line"),
    };
    let enter = ui.input().preedit.is_empty()
        && !ui.input().shift && (ui.key_pressed(Key::Enter)
            || ui.input().shortcuts.contains(&Shortcut::new(Key::Enter))
            || ui.input().shortcuts.contains(&Shortcut::command(Key::Enter)));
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
    if ui.button(t(state.language, "附件", "Attachments")).icon(IconName::Paperclip).icon_only().ghost().small().tooltip(t(state.language, "上传图片/TXT/MD/PDF", "Attach an image, TXT, MD or PDF")).clicked() {
        actions.push(UiAction::RequestAgentAttachmentDialog);
    }
    let model = state.agent.model_name.trim();
    let model = if model.is_empty() { t(state.language, "模型", "Model") } else { model };
    let name = short_model(ui, model);
    if ui.button(name).icon_end(IconName::ChevronDown).ghost().small().tooltip(model).clicked() {
        state.agent.provider_picker_open = !state.agent.provider_picker_open;
    }
}

/// 为附件、下拉箭头和发送操作预留空间。
fn short_model(ui: &mut Ui<'_>, model: &str) -> String {
    let name = model.rsplit('/').find(|s| !s.is_empty()).unwrap_or(model);
    let width = (ui.available_width() - 144.0).max(60.0);
    let font = cpui::Font::ui(ui.theme().font_size_sm);
    let fonts = ui.font_system();
    if fonts.measure(font, name) <= width { return name.to_owned(); }
    let end = fonts.index_at(font, name, cpui::TextDirection::Ltr, width - fonts.measure(font, "…"));
    format!("{}…", &name[..end])
}

/// 在输入框下方显示可直接切换的设置及用量。
pub(super) fn render_options(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(3).items_center().children(|ui| {
        render_permission(ui, state, actions);
        let effort = state.agent.reasoning_effort;
        let label = if state.language == crate::UiLanguage::EnUs {
            use crate::AgentReasoningEffort::*;
            match effort { Default => "Default", Low => "Low", Medium => "Medium", High => "High" }
        } else { effort.label() };
        let text = format!("{} · {label}", t(state.language, "推理", "Effort"));
        if ui.button(text).ghost().small().clicked() {
            actions.push(UiAction::Agent(AgentAction::CycleReasoningEffort));
        }
        ui.spacer();
        if ui.button(t(state.language, "压缩", "Compact")).icon(IconName::Layers).icon_only().ghost().small().tooltip(t(state.language, "压缩上下文（原文保留在历史存档）", "Compact context and keep history")).clicked() {
            actions.push(UiAction::Agent(AgentAction::CompactContext));
        }
        ui.text(format_token_count(state.agent.total_tokens)).text_sm().muted();
    });
}

/// 渲染可切换的权限按钮。
fn render_permission(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let permission = state.agent.permission_mode.trim_start_matches("权限：").trim_start_matches("权限:");
    let permission = match permission {
        "询问确认" => t(state.language, "询问确认", "Ask"),
        "自动批准" => t(state.language, "自动批准", "Auto"),
        "完全访问" => t(state.language, "完全访问", "Full access"),
        _ => permission,
    };
    if ui.button(permission).icon(IconName::Shield).ghost().small().clicked() {
        actions.push(UiAction::CycleAgentPermissionMode);
    }
}

/// 将发送操作放在工具栏最右侧。
fn render_actions(ui: &mut Ui<'_>, lang: crate::UiLanguage, streaming: bool, can_send: bool, actions: &mut Vec<UiAction>) -> bool {
    if !streaming {
        return ui.button(t(lang, "发送", "Send")).icon(IconName::Send).icon_only().primary().small()
            .disabled(!can_send).tooltip(t(lang, "发送消息 · Enter", "Send · Enter")).clicked();
    }
    let queued = ui.button(t(lang, "加入队列", "Queue")).icon(IconName::Plus).icon_only().outline().small()
        .disabled(!can_send).tooltip(t(lang, "加入排队 · Enter", "Queue · Enter")).clicked();
    if ui.button(t(lang, "停止", "Stop")).icon(IconName::Stop).icon_only().danger().small().tooltip(t(lang, "停止生成", "Stop generation")).clicked() {
        actions.push(UiAction::Agent(AgentAction::StopGeneration));
    }
    queued
}

/// 格式化工具栏令牌用量。
fn format_token_count(total: u64) -> String {
    if total >= 1_000_000 { format!("{:.1}M tok", total as f64 / 1_000_000.0) }
    else if total >= 1000 { format!("{:.1}k tok", total as f64 / 1000.0) }
    else { format!("{total} tok") }
}
