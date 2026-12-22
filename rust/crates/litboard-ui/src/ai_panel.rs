//! 升级版右侧 AI 助手面板：顶栏、历史会话搜索与批量删除、流式消息与工具/推理折叠卡片。

#[path = "ai_context_chips.rs"]
mod ai_context_chips;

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
    if state.agent.history_open { render_ai_history_panel(ui, state, palette, actions); }
    render_ai_messages(ui, state, palette, actions);
    if let Some(plan) = state.agent.plan.clone() { render_plan_progress_bar(ui, state, &plan, palette); }
    if let Some(approval) = state.agent.pending_approval.clone() { render_approval_bar(ui, &approval, palette, actions); }
    if state.agent.provider_picker_open { render_provider_picker(ui, state, palette, actions); }
    render_ai_composer(ui, state, palette, actions);
}

/// 渲染顶栏：当前会话名、运行态徽标、引文图徽标、历史会话开关与新建会话按钮。
fn render_ai_header(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let active_title = state.agent.active_session_id.as_ref()
        .and_then(|id| state.agent.sessions.iter().find(|s| &s.id == id))
        .map(|s| s.title.as_str()).unwrap_or("AI 调研助手");
    ui.row().w_fill().px(10).py(8).gap(6).items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(14).text_color(palette.accent_text);
        ui.text(active_title).font_semibold().truncate();
        if state.agent.is_streaming { ui.text("●").text_sm().text_color(palette.accent_text); }
        ui.spacer();
        let graph_lbl = state.agent.latest_graph_summary.as_ref().map_or_else(|| "引文图".into(), |s| format!("引文图 {}", s.node_count));
        let graph_btn = if state.agent.latest_graph_summary.is_some() { ui.button(&graph_lbl).icon(IconName::Sparkle).outline().small() } else { ui.button(&graph_lbl).icon(IconName::Sparkle).ghost().small() };
        if graph_btn.tooltip("打开纯 Rust 引文网络视图").clicked() { actions.push(UiAction::Agent(AgentAction::OpenCitationGraph)); }
        if ui.button("历史会话").icon(IconName::History).icon_only().ghost().small().tooltip("历史会话与搜索").clicked() { state.agent.history_open = !state.agent.history_open; }
        if ui.button("新建会话").icon(IconName::Plus).icon_only().ghost().small().tooltip("新建会话").clicked() { actions.push(UiAction::CreateAgentSession); }
    });
}

/// 渲染历史会话面板：按标题过滤、多选模式开关与全选/取消/批量删除条。
fn render_ai_history_panel(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let q = state.agent.history_filter.trim().to_ascii_lowercase();
    let filtered: Vec<_> = state.agent.sessions.iter()
        .filter(|s| q.is_empty() || s.title.to_ascii_lowercase().contains(&q)).cloned().collect();
    ui.column().w_fill().p(8).gap(6).bg(palette.page_bg).border(1, border).children(|ui| {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            ui.text_input(&mut state.agent.history_filter).placeholder("按标题过滤会话…").w_fill().small();
            let sel_lbl = if state.agent.history_select_mode { "完成" } else { "多选" };
            if ui.button(sel_lbl).ghost().small().clicked() {
                state.agent.history_select_mode = !state.agent.history_select_mode;
                if !state.agent.history_select_mode { state.agent.selected_history_ids.clear(); }
            }
        });
        render_history_rows(ui, state, &filtered, palette, actions);
        if state.agent.history_select_mode {
            render_history_bulk_bar(ui, state, &filtered, actions);
        }
    });
}

/// 渲染过滤后的历史会话条目列表（左对齐，支持单击切换、行内重命名、分支与多选勾选）。
fn render_history_rows(ui: &mut Ui<'_>, state: &mut UiViewState, filtered: &[AgentSessionSummaryView], palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if filtered.is_empty() { ui.text("没有匹配的历史会话。").text_sm().muted(); return; }
    for sess in filtered.iter().take(8) {
        if state.agent.renaming_session_id.as_deref() == Some(sess.id.as_str()) {
            render_history_rename_row(ui, state, &sess.id, actions);
            continue;
        }
        let active = state.agent.active_session_id.as_deref() == Some(sess.id.as_str());
        let checked = state.agent.selected_history_ids.contains(&sess.id);
        let bg = if active && !state.agent.history_select_mode { palette.accent_soft } else { palette.page_bg };
        let (mut do_rename, mut do_fork) = (false, false);
        let (_, row) = ui.row().w_fill().px(7).py(4).gap(4).items_center().rounded(6)
            .bg(bg).hover(|s| s.bg(palette.surface_2))
            .children_with_response(|ui| {
                if state.agent.history_select_mode { ui.text(if checked { "☑" } else { "☐" }).text_sm(); }
                if active && !state.agent.history_select_mode {
                    ui.text(&sess.title).text_sm().font_semibold().text_color(palette.accent_text).truncate();
                } else {
                    ui.text(&sess.title).text_sm().truncate();
                }
                ui.spacer();
                ui.text(format_args!("{}条", sess.msg_count)).text_sm().muted();
                if !state.agent.history_select_mode {
                    if ui.button("重命名").icon(IconName::Edit).icon_only().ghost().small().tooltip("重命名会话").clicked() { do_rename = true; }
                    if ui.button("分支").icon(IconName::Copy).icon_only().ghost().small().tooltip("从该会话创建分支").clicked() { do_fork = true; }
                }
            });
        if do_rename {
            state.agent.renaming_session_id = Some(sess.id.clone());
            state.agent.rename_draft = sess.title.clone();
        } else if do_fork {
            actions.push(UiAction::Agent(AgentAction::ForkSession(sess.id.clone())));
            state.agent.history_open = false;
        } else {
            if row.hovered() { ui.set_cursor(CursorIcon::Pointer); }
            if row.clicked() {
                if state.agent.history_select_mode {
                    if checked { state.agent.selected_history_ids.remove(&sess.id); } else { state.agent.selected_history_ids.insert(sess.id.clone()); }
                } else {
                    actions.push(UiAction::SelectAgentSession(sess.id.clone()));
                    state.agent.history_open = false;
                }
            }
        }
    }
}

/// 渲染单条历史会话的行内重命名输入框与确认/取消按钮。
fn render_history_rename_row(ui: &mut Ui<'_>, state: &mut UiViewState, sid: &str, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let resp = ui.text_input(&mut state.agent.rename_draft).placeholder("输入新会话标题…").w_fill().small().response();
        let commit = resp.submitted() || ui.button("保存").icon(IconName::Check).icon_only().primary().small().tooltip("确认重命名").clicked();
        if commit {
            let next = state.agent.rename_draft.trim().to_owned();
            if !next.is_empty() {
                actions.push(UiAction::Agent(AgentAction::RenameSession { session_id: sid.to_owned(), new_title: next }));
            }
            state.agent.renaming_session_id = None;
        } else if ui.button("取消").icon(IconName::Close).icon_only().ghost().small().tooltip("取消").clicked() {
            state.agent.renaming_session_id = None;
        }
    });
}

/// 渲染历史会话多选批量操作条（全选 / 取消 / 删除所选）。
fn render_history_bulk_bar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    filtered: &[AgentSessionSummaryView],
    actions: &mut Vec<UiAction>,
) {
    let selected_count = state.agent.selected_history_ids.len();
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text(format_args!("已选 {selected_count}")).text_sm().muted();
        ui.spacer();
        if ui.button("全选").ghost().small().clicked() {
            for s in filtered {
                state.agent.selected_history_ids.insert(s.id.clone());
            }
        }
        if ui.button("取消").ghost().small().clicked() {
            state.agent.selected_history_ids.clear();
            state.agent.history_select_mode = false;
        }
        if selected_count > 0 && ui.button("删除所选").icon(IconName::Trash).danger().small().clicked() {
            let ids: Vec<String> = state.agent.selected_history_ids.iter().cloned().collect();
            state.agent.selected_history_ids.clear();
            state.agent.history_select_mode = false;
            actions.push(UiAction::Agent(AgentAction::DeleteSessions(ids)));
        }
    });
}

/// 渲染历史消息与流式输出。
fn render_ai_messages(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (messages, streaming) = (state.agent.messages.clone(), state.agent.is_streaming);
    let (stream_text, stream_reason) = (state.agent.streaming_text.clone(), state.agent.streaming_reasoning.clone());
    let (stream_tools, status_text) = (state.agent.streaming_tools.clone(), state.agent.status_text.clone());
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
    crate::ai_state::ai_message_scroll::update(ui, &area, &mut state.agent);
}

/// 渲染未配置服务商 API Key 时的清晰引导卡片（一键打开设置或展开快捷配置）。
fn render_missing_key_banner(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.amber_soft).border(1, border).children(|ui| {
        ui.row().gap(6).items_center().children(|ui| {
            ui.icon(IconName::Alert).size(14).text_color(palette.amber_text);
            ui.text("尚未配置 LLM API Key").text_sm().font_semibold().text_color(palette.amber_text);
        });
        ui.text("填入 OpenAI / Anthropic / DeepSeek 密钥，或切换本机 Ollama 本地模型即可开始对话。").text_sm();
        ui.row().gap(6).children(|ui| {
            if ui.button("打开设置").icon(IconName::Settings).primary().small().clicked() { actions.push(UiAction::OpenSettings); }
            if ui.button("快捷配置").outline().small().clicked() { state.agent.provider_picker_open = true; }
        });
    });
}

/// 渲染空会话时的可点击引导建议芯片。
fn render_empty_suggestions(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let focus = state.selected_paper().map(|p| p.title.as_str()).unwrap_or("当前文献库");
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.text("AI 文献调研工作台").font_semibold();
        ui.text(format_args!("已接入真实多协议流式运行时与本地文献库工具，当前焦点：{focus}")).text_sm().muted();
        ui.flow().w_fill().gap(4).children(|ui| {
            for chip in ["总结当前文献的核心方法与公式", "检索库内相关主题文献并做对比表", "检查当前文献标签并补充阅读笔记"] {
                if ui.button(chip).outline().small().clicked() {
                    actions.push(UiAction::SendAgentPrompt(chip.into()));
                }
            }
        });
    });
}

/// 渲染单条持久化消息气泡（支持推理折叠、工具调用折叠卡片、分叉入口与原生 Markdown/2D LaTeX）。
fn render_message_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    idx: usize,
    msg: &AgentMessageView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let is_user = msg.role == "user";
    let is_err = msg.role == "error";
    let bg = if is_user { palette.accent_soft } else if is_err { palette.amber_soft } else { palette.surface_2 };
    let role_lbl = if is_user { "研究者" } else if is_err { "系统提示" } else { "AI 助手" };
    let role_color = if is_user { palette.accent_text } else if is_err { palette.amber_text } else { palette.text_secondary };
    ui.column().w_fill().p(8).gap(4).rounded(8).bg(bg).border(1, border).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(role_lbl).text_sm().font_semibold().text_color(role_color);
            ui.spacer();
            if !is_user && !is_err && ui.button("分叉").ghost().small().tooltip("从此处分叉为新会话继续探索").clicked() {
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

/// 渲染实时流式生成中的助手消息气泡（带流式光标与动态状态指示）。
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
            ui.text("AI 助手").text_sm().font_semibold().text_color(palette.accent_text);
            ui.spacer();
            ui.text(if status.is_empty() { "流式生成中…" } else { status }).text_sm().muted();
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
