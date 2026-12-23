//! 升级版右侧 AI 助手面板：顶栏、历史会话搜索与批量删除、流式消息与工具/推理折叠卡片。

#[path = "ai_context_chips.rs"]
mod ai_context_chips;
#[path = "ai_history.rs"]
mod ai_history;

use crate::research_view::t;
use crate::ai_panel_composer::{
    render_ai_composer, render_approval_bar, render_collapsible_reasoning,
    render_plan_progress_bar, render_provider_picker, render_tool_card,
};
use crate::ai_state::{
    AgentAction, AgentMessageView, AgentSessionSummaryView, AgentToolCallView,
};
use crate::markdown::render_markdown_interactive;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{CursorIcon, IconName, Ui};

/// 渲染升级版右侧 AI 助手面板（对齐 Electron 发布版全链路交互）。
pub(crate) fn render_ai_panel(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    render_ai_header(ui, state, palette, actions);
    ai_context_chips::render_context_chips(ui, state, palette, actions);
    if state.agent.history_open { ai_history::render(ui, state, palette, actions); }
    render_ai_messages(ui, state, palette, actions);
    if let Some(plan) = state.agent.plan.clone() { render_plan_progress_bar(ui, state, &plan, palette); }
    if let Some(approval) = state.agent.pending_approval.clone() { render_approval_bar(ui, &approval, palette, actions); }
    if state.agent.provider_picker_open { render_provider_picker(ui, state, palette, actions); }
    render_ai_composer(ui, state, palette, actions);
}

/// 渲染助手栏标题。
fn render_ai_header(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let active_title = state.agent.active_session_id.as_ref()
        .and_then(|id| state.agent.sessions.iter().find(|s| &s.id == id))
        .map(|s| s.title.as_str()).unwrap_or(palette.t("AI 调研助手","Research assistant"));
    ui.row().w_fill().px(10).py(8).gap(6).items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(14).text_color(palette.accent_text);
        ui.text(active_title).font_semibold().truncate();
        if state.agent.is_streaming { ui.text("●").text_sm().text_color(palette.accent_text); }
        ui.spacer();
        let graph_lbl = state.agent.latest_graph_summary.as_ref().map_or_else(|| t(state.language, "引文图", "Citation graph").into(), |s| format!("{} {}", palette.t("引文图", "Graph"), s.node_count));
        let graph_btn = if state.agent.latest_graph_summary.is_some() { ui.button(&graph_lbl).icon(IconName::Sparkle).outline().small() } else { ui.button(&graph_lbl).icon(IconName::Sparkle).ghost().small() };
        if graph_btn.tooltip("打开纯 Rust 引文网络视图").clicked() { actions.push(UiAction::Agent(AgentAction::OpenCitationGraph)); }
        if ui.button(t(state.language, "历史会话", "History")).icon(IconName::History).icon_only().ghost().small().tooltip("历史会话与搜索").clicked() { state.agent.pending_history_delete.clear(); state.agent.history_open = !state.agent.history_open; }
        if ui.button(t(state.language, "新建会话", "New chat")).icon(IconName::Plus).icon_only().ghost().small().tooltip(t(state.language, "新建会话", "New chat")).clicked() { actions.push(UiAction::CreateAgentSession); }
    });
}

/// 渲染历史消息与流式输出。
fn render_ai_messages(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let streaming = state.agent.is_streaming;
    let messages = std::mem::take(&mut state.agent.messages);
    let stream_text = std::mem::take(&mut state.agent.streaming_text);
    let stream_reason = std::mem::take(&mut state.agent.streaming_reasoning);
    let stream_tools = std::mem::take(&mut state.agent.streaming_tools);
    let status_text = std::mem::take(&mut state.agent.status_text);
    let (_, area) = ui.key("agent-messages", |ui| {
        let scroll = ui.scroll().fill().p(10).gap(8);
        let scroll = if state.agent.message_scroll.auto_scroll_bottom { scroll.stick_to_end() } else { scroll };
        scroll.children_with_response(|ui| {
            if !state.agent.api_key_configured { render_missing_key_banner(ui, state, palette, actions); }
            if messages.is_empty() && !streaming { render_empty_suggestions(ui, state, palette, actions); return; }
            for (idx, msg) in messages.iter().enumerate() { render_message_card(ui, state, idx, msg, palette, actions); }
            if streaming { render_streaming_card(ui, state, &stream_text, &stream_reason, &stream_tools, &status_text, palette, actions); }
        })
    });
    state.agent.messages = messages;
    state.agent.streaming_text = stream_text;
    state.agent.streaming_reasoning = stream_reason;
    state.agent.streaming_tools = stream_tools;
    state.agent.status_text = status_text;
    crate::ai_state::ai_message_scroll::update(ui, &area, &mut state.agent);
}

/// 提示配置密钥。
fn render_missing_key_banner(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.amber_soft).border(1, border).children(|ui| {
        ui.row().gap(6).items_center().children(|ui| {
            ui.icon(IconName::Alert).size(14).text_color(palette.amber_text);
            ui.text(palette.t("尚未配置 LLM API Key","No API key configured")).text_sm().font_semibold().text_color(palette.amber_text);
        });
        ui.text(palette.t("填入 OpenAI / Anthropic / DeepSeek 密钥，或切换本机 Ollama 本地模型即可开始对话。","Add a provider key or select a local Ollama model to start.")).text_sm();
        ui.row().gap(6).children(|ui| {
            if ui.button(t(state.language, "打开设置", "Settings")).icon(IconName::Settings).primary().small().clicked() { actions.push(UiAction::OpenSettings); }
            if ui.button(t(state.language, "快捷配置", "Quick setup")).outline().small().clicked() { state.agent.provider_picker_open = true; }
        });
    });
}

/// 渲染空会话时的可点击引导建议芯片。
fn render_empty_suggestions(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let focus = state.selected_paper().map(|p| p.title.as_str()).unwrap_or(t(state.language, "当前文献库", "Library"));
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.text(palette.t("AI 文献调研工作台","Research assistant")).font_semibold();
        ui.text(format_args!("{}  {focus}", palette.t("当前焦点","Current focus"))).text_sm().muted();
        ui.flow().w_fill().gap(4).children(|ui| {
            for chip in [palette.t("总结当前文献的核心方法与公式","Summarize methods and equations"), palette.t("检索库内相关主题文献并做对比表","Compare related papers"), palette.t("检查当前文献标签并补充阅读笔记","Review tags and notes")] {
                if ui.button(chip).outline().small().clicked() {
                    actions.push(UiAction::SendAgentPrompt(chip.into()));
                }
            }
        });
    });
}

/// 显示一条会话消息。
fn render_message_card(ui: &mut Ui<'_>,state: &mut UiViewState,idx: usize,msg: &AgentMessageView,palette: &UiPalette,actions: &mut Vec<UiAction>,) {
    let border = ui.theme().border;
    let is_user = msg.role == "user";
    let is_err = msg.role == "error";
    let bg = if is_user { palette.accent_soft } else if is_err { palette.amber_soft } else { palette.surface_2 };
    let role_lbl = if is_user { t(state.language, "研究者", "Researcher") } else if is_err { t(state.language, "系统提示", "System") } else { palette.t("AI 助手","AI assistant") };
    let role_color = if is_user { palette.accent_text } else if is_err { palette.amber_text } else { palette.text_secondary };
    ui.column().w_fill().p(8).gap(4).rounded(8).bg(bg).border(1, border).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(role_lbl).text_sm().font_semibold().text_color(role_color);
            ui.spacer();
            if !is_user && !is_err && ui.button(palette.t("分叉", "Fork")).ghost().small().tooltip(palette.t("从此处分叉为新会话继续探索", "Fork into a new conversation")).clicked() {
                actions.push(UiAction::Agent(AgentAction::ForkSessionAt(idx)));
            }
        });
        if let Some(reason) = &msg.reasoning { render_collapsible_reasoning(ui, state, idx, reason, palette); }
        if !msg.tool_calls.is_empty() {
            ui.column().w_fill().gap(1).children(|ui| {
                for tool in &msg.tool_calls { render_tool_card(ui, state, tool, palette); }
            });
        }
        if !msg.content.is_empty() { render_markdown_interactive(ui, &msg.content, palette, actions); }
    });
}

/// 渲染生成中的回复与状态。
#[allow(clippy::too_many_arguments)]
fn render_streaming_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    text: &str,
    reasoning: &str,
    tools: &[AgentToolCallView],
    status: &str,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().accent;
    ui.column().w_fill().p(8).gap(4).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(palette.t("AI 助手","AI assistant")).text_sm().font_semibold().text_color(palette.accent_text);
            ui.spacer();
            ui.text(if status.is_empty() { palette.t("流式生成中…", "Generating…") } else { status }).text_sm().muted();
        });
        if !reasoning.is_empty() {
            render_collapsible_reasoning(ui, state, usize::MAX, reasoning, palette);
        }
        if !tools.is_empty() {
            ui.column().w_fill().gap(1).children(|ui| {
                for tool in tools { render_tool_card(ui, state, tool, palette); }
            });
        }
        let body = if text.is_empty() { "正在思考… ▌".to_owned() } else { format!("{text} ▌") };
        render_markdown_interactive(ui, &body, palette, actions);
    });
}
