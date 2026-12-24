//! 渲染助手输入框、发送工具栏与常驻的权限和推理强度按钮。

use crate::research_view::t;
use crate::ai_state::AgentAction;
use crate::state::{UiAction, UiViewState};
use cpui::{Font, IconName, Key, Shortcut, Style, Ui};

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
    let compact = ui.available_width() < 340.0 + f32::from(state.settings.font_scale_pct.saturating_sub(100));
    let (short, full) = match (state.agent.is_streaming, state.settings.allow_steering) {
        (true, false) => (t(lang, "起草下一条消息", "Draft your next message"), t(lang, "排队已关闭，可先起草下一条消息", "Queue disabled · Draft your next message")),
        (true, true) => (t(lang, "补充要求 · Enter 排队", "Enter to queue"), t(lang, "输入补充要求 · Enter 排队", "Enter to queue · Shift+Enter for a new line")),
        _ => (t(lang, "向 AI 提问 · Enter 发送", "Ask AI · Enter to send"), t(lang, "向 AI 提问 · Shift+Enter 换行", "Enter to send · Shift+Enter for a new line")),
    };
    let enter = ui.input().preedit.is_empty()
        && !ui.input().shift && (ui.key_pressed(Key::Enter)
            || ui.input().shortcuts.contains(&Shortcut::new(Key::Enter))
            || ui.input().shortcuts.contains(&Shortcut::command(Key::Enter)));
    let rows = if ui.window_size().1 <= 720.0 { (3, 4) } else { (4, 6) };
    let input = ui.textarea(&mut state.agent.draft_input).multiline(rows.0).max_rows(rows.1)
        .placeholder(if compact { short } else { full }).w_fill().unframed().tooltip(full);
    let response = if enter { input.read_only().response() } else { input.response() };
    state.agent.editor_focused |= response.focused();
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
    render_semantic_access(ui, state);
    let model = state.agent.model_name.trim();
    let model = if model.is_empty() { t(state.language, "模型", "Model") } else { model };
    let name = short_model(ui, model, state);
    if ui.button(name).icon_end(IconName::ChevronDown).ghost().small().tooltip(model).clicked() {
        state.agent.provider_picker_open = !state.agent.provider_picker_open;
    }
}

/// 仅授权下一轮，不跨会话延续。
fn render_semantic_access(ui: &mut Ui<'_>, state: &mut UiViewState) {
    let enabled = &mut state.agent.semantic_next;
    let label = t(state.language, "语义", "Semantic");
    let button = if *enabled { ui.button(label).primary() } else { ui.button(label).ghost() };
    let tip = t(state.language, "仅下一轮允许将检索词或段落发送到 OpenAlex 做语义检索",
        "Allow the next turn to send a search phrase or passage to OpenAlex for semantic search");
    if button.small().disabled(state.agent.is_streaming).tooltip(tip).clicked() { *enabled = !*enabled; }
}

/// 为语义开关和发送操作保留宽度。
fn short_model(ui: &mut Ui<'_>, model: &str, state: &UiViewState) -> String {
    let name = model.rsplit('/').find(|s| !s.is_empty()).unwrap_or(model);
    let theme = ui.theme();
    let semantic = t(state.language, "语义", "Semantic");
    let label_width = ui.font_system().measure(Font::ui(theme.font_size_sm), semantic);
    let icon_buttons = if state.agent.is_streaming { 3.0 } else { 2.0 };
    let reserved = icon_buttons * theme.control_height_sm + label_width + 76.0;
    let width = (ui.available_width() - reserved).max(10.0);
    super::fit_label(ui, name, width)
}

/// 保持权限、推理和压缩操作可达。
pub(super) fn render_options(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let compact = ui.available_width() < 256.0 + f32::from(state.settings.font_scale_pct.saturating_sub(100));
    let row = if compact { Style::row().flex_wrap() } else { Style::row() };
    ui.container(row.w_fill().gap(3).items_center()).children(|ui| {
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
        if !compact { ui.spacer(); }
        render_context_usage(ui, state, actions);
    });
}

/// 显示压缩入口和令牌用量。
fn render_context_usage(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().gap(3).items_center().children(|ui| {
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
