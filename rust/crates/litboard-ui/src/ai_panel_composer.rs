//! AI 助手面板底部组件：待审批写入确认条、服务商/模型快捷切换器与多模态输入发送/停止栏。

#[path = "ai_composer_controls.rs"]
mod ai_composer_controls;

use crate::ai_state::{
    AgentAction, AgentApprovalView, AgentPlanStepView, AgentPlanView, AgentSaveDestination, AgentToolCallView,
};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{CursorIcon, Font, IconName, TextDirection, Ui};

/// 渲染写入类工具待确认审批条（「批准本次」/「拒绝」）。
pub(crate) fn render_approval_bar(ui: &mut Ui<'_>, approval: &AgentApprovalView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if approval.tool == "choose_save_location" {
        render_save_location(ui, approval, palette, actions);
        return;
    }
    let border = ui.theme().accent;
    ui.column().w_fill().p(9).gap(6).bg(palette.amber_soft).border(1, border).children(|ui| {
        ui.row().gap(6).items_center().children(|ui| {
            ui.icon(IconName::Shield).size(14).text_color(palette.amber_text);
            ui.text(format_args!("{}  {}", palette.t("待审批操作","Approval required"), approval.tool)).text_sm().font_semibold().text_color(palette.amber_text);
        });
        ui.text(&approval.summary).text_sm();
        for line in &approval.diff {
            let color = if line.starts_with('-') { ui.theme().danger } else { ui.theme().success };
            ui.text(line).mono().text_sm().text_color(color).w_fill().truncate();
        }
        ui.row().w_fill().gap(6).justify_end().children(|ui| {
            if ui.button(palette.t("拒绝","Deny")).icon(IconName::Close).outline().small().clicked() { actions.push(UiAction::Agent(AgentAction::DenyToolCall(approval.id.clone()))); }
            if ui.button(palette.t("批准本次","Approve once")).icon(IconName::Check).primary().small().clicked() { actions.push(UiAction::Agent(AgentAction::ApproveToolCall(approval.id.clone()))); }
        });
    });
}

/// 显示会话目录、原生目录选择及取消。
fn render_save_location(ui: &mut Ui<'_>, approval: &AgentApprovalView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.column().w_fill().p(8).gap(5).bg(palette.amber_soft).children(|ui| {
        ui.text(&approval.summary).text_sm();
        ui.flow().w_fill().gap(4).children(|ui| {
            for (title, choice) in [
                (palette.t("当前会话文件夹", "Session folder"), AgentSaveDestination::Session),
                (palette.t("选择目录…", "Choose folder…"), AgentSaveDestination::Browse),
                (palette.t("取消", "Cancel"), AgentSaveDestination::Cancel),
            ] {
                let button = ui.button(title).small();
                let button = if choice == AgentSaveDestination::Session { button.primary() } else { button.outline() };
                if button.clicked() {
                    actions.push(UiAction::Agent(AgentAction::SaveDestination(approval.id.clone(), choice)));
                }
            }
        });
    });
}

/// 渲染模型切换面板和设置入口。
pub(crate) fn render_provider_picker(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    ui.column().w_fill().p(8).gap(5).bg(palette.page_bg).border(1, border).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(palette.t("服务商与模型", "Providers and models")).text_sm().font_semibold();
            ui.spacer();
            if ui.button(palette.t("关闭", "Close")).icon(IconName::Close).icon_only().ghost().small().tooltip(palette.t("关闭", "Close")).clicked() {
                state.agent.provider_picker_open = false;
            }
        });
        render_presets(ui, state, palette, actions);
        let manage = palette.t("管理服务商与模型", "Manage providers and models");
        let width = ui.available_width();
        let label = fit_label(ui, manage, width - 52.0);
        if ui.button(label).icon(IconName::Settings).ghost().small().w_fill().tooltip(manage).clicked() {
            state.agent.provider_picker_open = false;
            state.settings.active_tab = crate::SettingsTab::Integrations;
            actions.push(UiAction::OpenSettings);
        }
    });
}

/// 展示模型列表并切换到选中项。
fn render_presets(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let height = (ui.window_size().1 - 530.0).clamp(80.0, 190.0);
    ui.scroll().w_fill().max_h(height).gap(2).children(|ui| {
        for (idx, preset) in state.agent.provider_presets.iter().enumerate() {
            let active = idx == state.agent.active_preset_index;
            let bg = if active { palette.accent_soft } else { palette.page_bg };
            let (_, row) = ui.row().w_fill().px(8).py(5).gap(6).items_center().rounded(6)
                .bg(bg).hover(|s| s.bg(palette.surface_2))
                .children_with_response(|ui| {
                    if active {
                        ui.text(&preset.label).text_sm().font_semibold().text_color(palette.accent_text).w_fill().truncate();
                    } else {
                        ui.text(&preset.label).text_sm().w_fill().truncate();
                    }
                    if active { ui.icon(IconName::Check).size(12).text_color(palette.accent_text); }
                });
            if row.hovered() { ui.set_cursor(CursorIcon::Pointer); }
            if row.clicked() {
                actions.push(UiAction::Agent(AgentAction::SelectProviderPreset(idx)));
                state.agent.provider_picker_open = false;
            }
        }
    });
}

/// 渲染全宽输入框及底部工具栏。
pub(crate) fn render_ai_composer(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    ui.column().w_fill().px(8).py(6).gap(5).children(|ui| {
        render_composer_chips(ui, state, actions);
        ui.column().w_fill().px(6).py(8).gap(6).rounded(12).bg(palette.card_bg).border(1, border).children(|ui| {
            ai_composer_controls::render(ui, state, actions);
        });
        ai_composer_controls::render_options(ui, state, actions);
    });
}

/// 让较多队列条目与附件独立滚动。
fn render_composer_chips(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let count = state.agent.pending_steering.len() + state.agent.pending_attachments.len();
    if count == 0 { return; }
    let chips = |ui: &mut Ui<'_>| {
        render_steering_queue_bar(ui, state, actions);
        render_pending_attachment_chips(ui, state, actions);
    };
    if ui.window_size().1 <= 720.0 && count > 2 { ui.scroll().w_fill().max_h(88).children(chips); }
    else { ui.column().w_fill().gap(5).children(chips); }
}

/// 用当前字号截短工具标签。
pub(crate) fn fit_label(ui: &Ui<'_>, text: &str, width: f32) -> String {
    let fonts = ui.font_system();
    let font = Font::ui(ui.theme().font_size_sm);
    if fonts.measure(font, text) <= width { return text.to_owned(); }
    let prefix = (width - fonts.measure(font, "…") - 4.0).max(0.0);
    let end = fonts.index_at(font, text, TextDirection::Ltr, prefix);
    format!("{}…", text[..end].trim_end())
}

/// 渲染待发送的补充要求。
fn render_steering_queue_bar(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    if state.agent.pending_steering.is_empty() { return; }
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text(format_args!("{} ({})", crate::research_view::t(state.language, "排队", "Queued"), state.agent.pending_steering.len())).text_sm().muted();
        ui.spacer();
        if ui.button(crate::research_view::t(state.language, "清空", "Clear")).ghost().small().clicked() {
            actions.push(UiAction::Agent(AgentAction::ClearSteering));
        }
    });
    ui.flow().w_fill().gap(4).children(|ui| {
        for (idx, item) in state.agent.pending_steering.iter().enumerate() {
            let short: String = item.chars().take(24).collect();
            let label = if item.chars().count() > 24 { format!("{short}…") } else { short };
            if ui.badge(&label).closable().closed() {
                actions.push(UiAction::Agent(AgentAction::RemoveSteering(idx)));
            }
        }
    });
}

/// 让待发送附件保持在侧栏宽度内。
fn render_pending_attachment_chips(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    if state.agent.pending_attachments.is_empty() { return; }
    let width = ui.available_width() - 45.0;
    ui.flow().w_fill().gap(4).children(|ui| {
        for (idx, att) in state.agent.pending_attachments.iter().enumerate() {
            let label = format!("[{}] {} ({})", att.kind, att.name, att.size_label);
            let short = fit_label(ui, &label, width);
            if ui.badge(short).primary().closable().tooltip(&label).closed() {
                actions.push(UiAction::RemovePendingAgentAttachment(idx));
            }
        }
    });
}

/// 渲染可折叠的模型推理过程区块（左对齐紧凑行）。
pub(crate) fn render_collapsible_reasoning(ui: &mut Ui<'_>, state: &mut UiViewState, key: usize, reasoning: &str, palette: &UiPalette) {
    let open = state.agent.expanded_reasoning_ids.contains(&key);
    let (_, row) = ui.row().w_fill().px(4).py(2).gap(4).items_center().rounded(5)
        .hover(|s| s.bg(palette.page_bg))
        .children_with_response(|ui| {
            let label = if open { palette.t("▾ 思考过程", "▾ Reasoning") } else { palette.t("▸ 思考过程", "▸ Reasoning") };
            ui.text(label).text_sm().muted();
        });
    if row.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if row.clicked() {
        if open { state.agent.expanded_reasoning_ids.remove(&key); } else { state.agent.expanded_reasoning_ids.insert(key); }
    }
    if open {
        ui.column().w_fill().px(8).py(5).rounded(6).bg(palette.page_bg).children(|ui| {
            ui.text(reasoning).text_sm().muted();
        });
    }
}

/// 渲染现代 Agent 风格的单行紧凑工具调用条（左对齐、无高大按钮框、点击原地展开详情）。
pub(crate) fn render_tool_card(ui: &mut Ui<'_>, state: &mut UiViewState, tool: &AgentToolCallView, palette: &UiPalette) {
    let open = state.agent.expanded_tool_ids.contains(&tool.id);
    let hint = compact_tool_arg_hint(&tool.args);
    let (_, row) = ui.row().w_fill().px(6).py(3).gap(5).items_center().rounded(5)
        .hover(|s| s.bg(palette.page_bg))
        .children_with_response(|ui| {
            ui.text(if open { "▾" } else { "▸" }).text_sm().muted();
            ui.icon(IconName::Wrench).size(11).text_color(palette.text_secondary);
            ui.text(&tool.name).text_sm().mono().font_semibold();
            if !hint.is_empty() { ui.text(&hint).text_sm().muted().truncate(); }
            ui.spacer();
            if tool.interrupted {
                ui.text(palette.t("结果未确认", "Unconfirmed")).text_sm().text_color(palette.amber_text);
            } else if tool.finished {
                ui.icon(IconName::Check).size(11).text_color(palette.accent_text);
            } else {
                ui.text("…").text_sm().text_color(palette.accent_text);
            }
        });
    if row.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if row.clicked() {
        if open { state.agent.expanded_tool_ids.remove(&tool.id); } else { state.agent.expanded_tool_ids.insert(tool.id.clone()); }
    }
    if open {
        ui.column().w_fill().ml(14).px(7).py(5).gap(2).rounded(5).bg(palette.page_bg).children(|ui| {
            if !tool.args.is_empty() { ui.text(format_args!("{}{}", palette.t("参数：", "Arguments: "), tool.args)).text_sm().mono().muted(); }
            if !tool.summary.is_empty() { ui.text(format_args!("{}{}", palette.t("结果：", "Result: "), tool.summary)).text_sm(); }
        });
    }
}

/// 截取工具参数，避免复制完整内容。
fn compact_tool_arg_hint(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" { return String::new(); }
    let mut chars = trimmed.trim_start_matches('{').trim_end_matches('}').chars().filter(|c| *c != '"');
    let short: String = chars.by_ref().take(28).collect();
    if chars.next().is_some() { format!("{short}…") } else { short }
}

/// 渲染默认折叠的单行调研计划进度条（点击展开步骤与 `[cN]` 证据徽标）。
pub(crate) fn render_plan_progress_bar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    plan: &AgentPlanView,
    palette: &UiPalette,
) {
    let border = ui.theme().border;
    let done = plan.steps.iter().filter(|s| s.status == "completed").count();
    let expanded = state.agent.plan_expanded;
    ui.column().w_fill().px(9).py(5).gap(3).bg(palette.page_bg).border(1, border).children(|ui| {
        let (_, head) = ui.row().w_fill().gap(5).items_center().children_with_response(|ui| {
            ui.text(if expanded { "▾" } else { "▸" }).text_sm().muted();
            ui.icon(IconName::Checklist).size(12).text_color(palette.accent_text);
            ui.text(&plan.goal).text_sm().font_semibold().truncate();
            ui.spacer();
            ui.text(format_args!("{done}/{}", plan.steps.len())).text_sm().text_color(palette.accent_text).font_semibold();
        });
        if head.hovered() { ui.set_cursor(CursorIcon::Pointer); }
        if head.clicked() { state.agent.plan_expanded = !expanded; }
        if !expanded { return; }
        for step in &plan.steps { render_plan_step(ui, step, palette); }
    });
}

/// 展示步骤的依赖、证据、附件和备注。
fn render_plan_step(ui: &mut Ui<'_>, step: &AgentPlanStepView, palette: &UiPalette) {
    let mark = match step.status.as_str() { "completed" => "✓", "in_progress" => "●", "blocked" => "!", _ => "○" };
    {
        let line = ui.text(format_args!("{mark} {}", step.content)).text_sm();
        if step.status == "completed" { let _ = line.muted(); }
    }
    for (label, items) in [
        (palette.t("依赖", "Depends on"), &step.depends_on),
        (palette.t("工具证据", "Tool evidence"), &step.evidence_ids),
        (palette.t("附件", "Attachments"), &step.artifacts),
    ] {
        if !items.is_empty() { ui.text(format_args!("{label} · {}", items.join("、"))).text_sm().muted(); }
    }
    if !step.note.is_empty() { ui.text(&step.note).text_sm().muted(); }
}
