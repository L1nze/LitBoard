//! 升级版右侧 AI 助手面板：顶栏、历史会话搜索与批量删除、流式消息与工具/推理折叠卡片。

#[path = "ai_context_chips.rs"]
mod ai_context_chips;
#[path = "ai_history.rs"]
mod ai_history;

use crate::research_view::t;
use crate::ai_panel_composer::{
    render_ai_composer, render_approval_bar, render_collapsible_reasoning, fit_label,
    render_plan_progress_bar, render_provider_picker, render_tool_card,
};
use crate::ai_state::message_actions::{key_for_bubble, render_buttons, render_edit};
use crate::ai_state::{
    AgentAction, AgentMessageView, AgentSessionSummaryView, AgentToolCallView,
};
use crate::markdown::render_markdown_interactive;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{CursorIcon, IconName, Ui};

/// 渲染助手面板及已保存文件。
pub(crate) fn render_ai_panel(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (_, panel) = ui.column().fill().children_with_response(|ui| {
        render_ai_header(ui, state, palette, actions);
        ai_context_chips::render_context_chips(ui, state, palette, actions);
        if state.agent.history_open { ai_history::render(ui, state, palette, actions); }
        render_ai_messages(ui, state, palette, actions);
        render_auxiliary_cards(ui, state, palette, actions);
        render_ai_composer(ui, state, palette, actions);
    });
    crate::file_drop::agent(ui, panel.rect(), state, actions);
}

/// 在矮窗限制附加卡片占用的高度。
fn render_auxiliary_cards(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let agent = &state.agent;
    let plan = agent.plan.clone();
    if plan.is_none() && agent.pending_approval.is_none() && !agent.provider_picker_open && agent.saved_attachments.is_empty() {
        return;
    }
    let simultaneous = agent.history_open;
    let cards = |ui: &mut Ui<'_>| {
        if let Some(plan) = plan { render_active_plan(ui, state, &plan, palette, actions); }
        if let Some(approval) = state.agent.pending_approval.clone() { render_approval_bar(ui, &approval, palette, actions); }
        if state.agent.provider_picker_open { render_provider_picker(ui, state, palette, actions); }
        render_saved_attachments(ui, &state.agent.saved_attachments, palette, actions);
    };
    let height = ui.window_size().1;
    if height <= 720.0 {
        let limit = height * if simultaneous { 0.18 } else { 0.28 };
        ui.scroll().w_fill().max_h(limit).children(cards);
    } else { cards(ui); }
}

/// 显示可打开的历史会话附件。
fn render_saved_attachments(
    ui: &mut Ui<'_>, files: &[crate::ai_state::AgentSavedAttachment], palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    if files.is_empty() { return; }
    ui.column().w_fill().px(10).py(4).gap(4).children(|ui| {
        ui.text(palette.t("已保存附件", "Saved attachments")).text_sm().muted();
        ui.scroll().w_fill().h((files.len() as f32 * 31.0).min(96.0)).children(|ui| {
            render_attachment_chips(ui, files, actions);
        });
    });
}

/// 渲染附件按钮和点击动作。
fn render_attachment_chips(ui: &mut Ui<'_>, files: &[crate::ai_state::AgentSavedAttachment], actions: &mut Vec<UiAction>) {
    if files.is_empty() { return; }
    ui.flow().w_fill().gap(4).children(|ui| {
        for file in files {
            let button = ui.button(&file.caption).outline().small();
            let button = if file.details.is_empty() { button } else { button.tooltip(&file.details) };
            if button.clicked() { actions.push(UiAction::Agent(AgentAction::JumpToLitboardLink(file.link.clone()))); }
        }
    });
}

/// 展示计划并发送待执行步骤选择。
fn render_active_plan(
    ui: &mut Ui<'_>, state: &mut UiViewState, plan: &crate::ai_state::AgentPlanView,
    palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    if plan.steps.is_empty() { return; }
    render_plan_progress_bar(ui, state, plan, palette);
    if !state.agent.is_streaming && plan.next_step().is_some()
        && ui.button(palette.t("继续计划", "Resume plan")).ghost().small().clicked()
    {
        actions.push(UiAction::Agent(AgentAction::ResumeResearchPlan));
    }
}

/// 给助手标题和会话操作分配宽度。
fn render_ai_header(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let active_title = state.agent.active_session_id.as_ref()
        .and_then(|id| state.agent.sessions.iter().find(|s| &s.id == id))
        .map(|s| s.title.as_str()).unwrap_or(palette.t("AI 调研助手", "Research assistant")).to_owned();
    let heading = if state.agent.messages.is_empty() && !state.agent.is_streaming {
        palette.t("AI 调研助手", "AI assistant")
    } else { &active_title };
    let compact = ui.available_width() < 320.0 + f32::from(state.settings.font_scale_pct.saturating_sub(100));
    ui.row().w_fill().px(10).py(8).gap(6).items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(14).text_color(palette.accent_text);
        let title = ui.text(heading).w_fill().font_semibold().truncate().response();
        ui.tooltip(&title, &active_title);
        if state.agent.is_streaming { ui.text("●").text_sm().text_color(palette.accent_text); }
        render_header_tools(ui, state, palette, actions, compact);
    });
}

/// 渲染引文图、历史与新建会话入口。
fn render_header_tools(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, compact: bool) {
    let graph = state.agent.latest_graph_summary.as_ref().map_or_else(
        || palette.t("引文图", "Citation graph").into(),
        |s| format!("{} {}", palette.t("引文图", "Graph"), s.node_count),
    );
    let button = ui.button(&graph).icon(IconName::Sparkle).small();
    let button = if state.agent.latest_graph_summary.is_some() { button.outline() } else { button.ghost() };
    if (if compact { button.icon_only() } else { button }).tooltip(&graph).clicked() {
        actions.push(UiAction::Agent(AgentAction::OpenCitationGraph));
    }
    let history = palette.t("历史会话", "History");
    if ui.button(history).icon(IconName::History).icon_only().ghost().small().tooltip(history).clicked() {
        state.agent.pending_history_delete.clear();
        state.agent.history_open = !state.agent.history_open;
    }
    let new = palette.t("新建会话", "New chat");
    if ui.button(new).icon(IconName::Plus).icon_only().ghost().small().disabled(state.agent.is_streaming).tooltip(new).clicked() {
        actions.push(UiAction::CreateAgentSession);
    }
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
        let pin = state.agent.message_scroll.auto_scroll_bottom && (!messages.is_empty() || streaming);
        let scroll = if pin { scroll.stick_to_end() } else { scroll };
        scroll.children_with_response(|ui| {
            if !state.agent.api_key_configured { render_missing_key_banner(ui, state, palette, actions); }
            if messages.is_empty() && !streaming && state.agent.show_suggestions {
                render_empty_suggestions(ui, state, palette, actions);
            }
            for (idx, msg) in messages.iter().enumerate() {
                ui.key(("agent-message", idx), |ui| render_message_card(ui, state, idx, msg, palette, actions));
            }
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
    let focus = state.focused_paper().map(|p| p.title.as_str()).unwrap_or(t(state.language, "当前文献库", "Library"));
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.text(palette.t("AI 文献调研工作台","Research assistant")).font_semibold();
        ui.text(format_args!("{}  {focus}", palette.t("当前焦点","Current focus"))).text_sm().muted();
        let width = ui.available_width() - 20.0;
        ui.flow().w_fill().gap(4).children(|ui| {
            for chip in [palette.t("总结当前文献的核心方法与公式","Summarize methods and equations"), palette.t("检索库内相关主题文献并做对比表","Compare related papers"), palette.t("检查当前文献标签并补充阅读笔记","Review tags and notes")] {
                let label = fit_label(ui, chip, width);
                if ui.button(label).outline().small().tooltip(chip).clicked() {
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
            render_buttons(ui, &state.agent, idx, msg, palette, actions);
            if let Some(key) = key_for_bubble(&state.agent, idx).filter(|_| matches!(msg.role.as_str(), "user" | "assistant"))
                && ui.button(palette.t("分叉", "Fork")).ghost().small().disabled(state.agent.is_streaming)
                    .tooltip(palette.t("从此处分叉为新会话继续探索", "Fork into a new conversation")).clicked()
            {
                actions.push(UiAction::Agent(AgentAction::Message(crate::ai_state::AgentMessageAction::Fork(key))));
            }
        });
        if render_edit(ui, &mut state.agent, idx, palette, actions) { return; }
        if let Some(reason) = &msg.reasoning { render_collapsible_reasoning(ui, state, idx, reason, palette); }
        render_tools_and_files(ui, state, &msg.tool_calls, palette, actions);
        if !msg.content.is_empty() { render_markdown_interactive(ui, &msg.content, palette, actions); }
    });
}

/// 在工具调用旁显示已登记的文件。
fn render_tools_and_files(
    ui: &mut Ui<'_>, state: &mut UiViewState, tools: &[AgentToolCallView], palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    if tools.is_empty() { return; }
    ui.column().w_fill().gap(1).children(|ui| {
        for tool in tools {
            render_tool_card(ui, state, tool, palette);
            render_attachment_chips(ui, &tool.saved_files, actions);
        }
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
        render_tools_and_files(ui, state, tools, palette, actions);
        let body = if text.is_empty() { palette.t("正在思考… ▌", "Thinking… ▌").to_owned() } else { format!("{text} ▌") };
        render_markdown_interactive(ui, &body, palette, actions);
    });
}
