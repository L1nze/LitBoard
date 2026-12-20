//! AI 助手面板底部组件：待审批写入确认条、服务商/模型快捷切换器与多模态输入发送/停止栏。

use crate::ai_state::{
    AgentAction, AgentApprovalView, AgentPlanView, AgentToolCallView,
};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{CursorIcon, IconName, Ui};

/// 渲染写入类工具待确认审批条（「批准本次」/「拒绝」）。
pub(crate) fn render_approval_bar(ui: &mut Ui<'_>, approval: &AgentApprovalView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().accent;
    ui.column().w_fill().p(9).gap(6).bg(palette.amber_soft).border(1, border).children(|ui| {
        ui.row().gap(6).items_center().children(|ui| {
            ui.icon(IconName::Shield).size(14).text_color(palette.amber_text);
            ui.text(format_args!("待审批写入：{}", approval.tool)).text_sm().font_semibold().text_color(palette.amber_text);
        });
        ui.text(&approval.summary).text_sm();
        ui.row().w_fill().gap(6).justify_end().children(|ui| {
            if ui.button("拒绝").icon(IconName::Close).outline().small().clicked() { actions.push(UiAction::Agent(AgentAction::DenyToolCall(approval.id.clone()))); }
            if ui.button("批准本次").icon(IconName::Check).primary().small().clicked() { actions.push(UiAction::Agent(AgentAction::ApproveToolCall(approval.id.clone()))); }
        });
    });
}

/// 渲染服务商/模型预设快捷切换与自定义端点/密钥配置面板。
pub(crate) fn render_provider_picker(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let presets = state.agent.provider_presets.clone();
    let active_idx = state.agent.active_preset_index;
    ui.column().w_fill().p(8).gap(5).bg(palette.page_bg).border(1, border).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text("切换服务商与模型").text_sm().font_semibold();
            ui.spacer();
            if ui.button("关闭").icon(IconName::Close).icon_only().ghost().small().clicked() {
                state.agent.provider_picker_open = false;
            }
        });
        for (idx, preset) in presets.iter().enumerate() {
            let active = idx == active_idx;
            let bg = if active { palette.accent_soft } else { palette.page_bg };
            let (_, row) = ui.row().w_fill().px(8).py(5).gap(6).items_center().rounded(6)
                .bg(bg).hover(|s| s.bg(palette.surface_2))
                .children_with_response(|ui| {
                    if active {
                        ui.text(&preset.label).text_sm().font_semibold().text_color(palette.accent_text).truncate();
                    } else {
                        ui.text(&preset.label).text_sm().truncate();
                    }
                    ui.spacer();
                    if active { ui.icon(IconName::Check).size(12).text_color(palette.accent_text); }
                });
            if row.hovered() { ui.set_cursor(CursorIcon::Pointer); }
            if row.clicked() {
                actions.push(UiAction::Agent(AgentAction::SelectProviderPreset(idx)));
                state.agent.provider_picker_open = false;
            }
        }
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text("推理强度").text_sm().muted();
            ui.spacer();
            if ui.button(state.agent.reasoning_effort.label()).outline().small().tooltip("点击切换：默认 / 低 / 中 / 高").clicked() {
                actions.push(UiAction::Agent(AgentAction::CycleReasoningEffort));
            }
        });
        render_custom_provider_inputs(ui, state, actions);
    });
}

/// 渲染自定义端点、模型与 API Key 输入及应用按钮。
fn render_custom_provider_inputs(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.text_input(&mut state.agent.quick_base_url).placeholder("Base URL（HTTPS 或 localhost）").w_fill().small();
    ui.text_input(&mut state.agent.quick_model).placeholder("模型名（如 gpt-4o-mini）").w_fill().small();
    ui.text_input(&mut state.agent.quick_api_key).placeholder("API Key（本地 Ollama 可留空）").w_fill().small();
    if ui.button("应用服务商配置").icon(IconName::Check).primary().small().w_fill().clicked() {
        actions.push(UiAction::Agent(AgentAction::ApplyQuickProviderConfig {
            base_url: state.agent.quick_base_url.trim().to_owned(),
            model: state.agent.quick_model.trim().to_owned(),
            api_key: state.agent.quick_api_key.trim().to_owned(),
        }));
        state.agent.provider_picker_open = false;
    }
}

/// 渲染底部统一输入卡片（两行极简布局：上方输入框+行内发送/排队/停止，下方精简工具栏）。
pub(crate) fn render_ai_composer(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let dropped = ui.dropped_files().to_vec();
    if !dropped.is_empty() {
        actions.push(UiAction::AttachAgentPaths(dropped.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()));
    }
    ui.column().w_fill().p(8).gap(4).bg(palette.surface_2).border(1, border).children(|ui| {
        render_steering_queue_bar(ui, state, actions);
        render_pending_attachment_chips(ui, state, actions);
        ui.column().w_fill().p(6).gap(4).rounded(10).bg(palette.page_bg).border(1, border).children(|ui| {
            render_composer_input_and_submit(ui, state, actions);
            render_composer_controls(ui, state, actions);
        });
    });
}

/// 渲染生成中排队的 Steering 补充要求胶囊条（支持单条移除与一键清空）。
fn render_steering_queue_bar(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    if state.agent.pending_steering.is_empty() { return; }
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text(format_args!("排队 ({})", state.agent.pending_steering.len())).text_sm().muted();
        ui.spacer();
        if ui.button("清空").ghost().small().clicked() {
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

/// 渲染待随下一条消息发送的多模态附件胶囊列表。
fn render_pending_attachment_chips(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    if state.agent.pending_attachments.is_empty() {
        return;
    }
    ui.flow().w_fill().gap(4).children(|ui| {
        for (idx, att) in state.agent.pending_attachments.iter().enumerate() {
            let label = format!("[{}] {} ({})", att.kind, att.name, att.size_label);
            if ui.badge(&label).primary().closable().closed() {
                actions.push(UiAction::RemovePendingAgentAttachment(idx));
            }
        }
    });
}

/// 渲染行内提问输入框与紧凑发送/排队/停止图标按钮（生成中按回车自动排队）。
fn render_composer_input_and_submit(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let trimmed = state.agent.draft_input.trim().to_owned();
    let has_payload = !trimmed.is_empty() || !state.agent.pending_attachments.is_empty();
    let placeholder = if state.agent.is_streaming { "生成中可输入补充要求，回车加入排队…" } else { "向 AI 提问，或拖入图片/PDF…" };
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let resp = ui.text_input(&mut state.agent.draft_input).placeholder(placeholder).w_fill().small().response();
        if state.agent.is_streaming {
            let queue_click = ui.button("加入队列").icon(IconName::Plus).icon_only().outline().small().tooltip("加入排队（当前轮结束后接续发送）").clicked();
            if (queue_click || resp.submitted()) && !trimmed.is_empty() {
                state.agent.draft_input.clear();
                actions.push(UiAction::Agent(AgentAction::EnqueueSteering(trimmed)));
            }
            if ui.button("停止").icon(IconName::Stop).icon_only().danger().small().tooltip("停止生成").clicked() {
                actions.push(UiAction::Agent(AgentAction::StopGeneration));
            }
        } else if (ui.button("发送").icon(IconName::Send).icon_only().primary().small().tooltip("发送消息").clicked() || resp.submitted()) && has_payload {
            state.agent.draft_input.clear();
            actions.push(UiAction::SendAgentPrompt(trimmed));
        }
    });
}

/// 渲染输入框下方的单行精简控制条（附件 / 模型与推理 / 权限 / 压缩 / Token）。
fn render_composer_controls(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let effort = state.agent.reasoning_effort.label();
    let model_btn = if effort == "默认" { format!("{} ▾", state.agent.model_name) } else { format!("{} · {effort} ▾", state.agent.model_name) };
    let short_perm = state.agent.permission_mode.trim_start_matches("权限：").trim_start_matches("权限:");
    ui.row().w_fill().gap(3).items_center().children(|ui| {
        if ui.button("附件").icon(IconName::Paperclip).icon_only().ghost().small().tooltip("上传图片/TXT/MD/PDF").clicked() {
            actions.push(UiAction::RequestAgentAttachmentDialog);
        }
        if ui.button(&model_btn).ghost().small().tooltip("切换服务商、模型与推理强度").clicked() {
            state.agent.provider_picker_open = !state.agent.provider_picker_open;
        }
        ui.spacer();
        if ui.button(short_perm).ghost().small().tooltip("点击切换权限档位（自动批准 / 询问确认 / 完全访问）").clicked() {
            actions.push(UiAction::CycleAgentPermissionMode);
        }
        if ui.button("压缩").icon(IconName::Layers).icon_only().ghost().small().tooltip("压缩上下文（原文保留在历史存档）").clicked() {
            actions.push(UiAction::Agent(AgentAction::CompactContext));
        }
        ui.text(format_token_count(state.agent.total_tokens)).text_sm().muted();
    });
}

/// 格式化 Token 用量展示文本（千位缩写）。
fn format_token_count(total: u64) -> String {
    if total == 0 {
        "0 tok".into()
    } else if total >= 1000 {
        format!("{:.1}k tok", total as f64 / 1000.0)
    } else {
        format!("{total} tok")
    }
}

/// 渲染可折叠的模型推理过程区块（左对齐紧凑行）。
pub(crate) fn render_collapsible_reasoning(ui: &mut Ui<'_>, state: &mut UiViewState, key: usize, reasoning: &str, palette: &UiPalette) {
    let open = state.agent.expanded_reasoning_ids.contains(&key);
    let (_, row) = ui.row().w_fill().px(4).py(2).gap(4).items_center().rounded(5)
        .hover(|s| s.bg(palette.page_bg))
        .children_with_response(|ui| {
            ui.text(if open { "▾ 思考过程" } else { "▸ 思考过程" }).text_sm().muted();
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
            if tool.finished {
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
            if !tool.args.is_empty() { ui.text(format_args!("参数：{}", tool.args)).text_sm().mono().muted(); }
            if !tool.summary.is_empty() { ui.text(format_args!("结果：{}", tool.summary)).text_sm(); }
        });
    }
}

/// 提取工具调用 JSON 参数的极简内联预览（如 `limit=5`），避免占据多余高度。
fn compact_tool_arg_hint(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" { return String::new(); }
    let clean: String = trimmed.trim_start_matches('{').trim_end_matches('}').replace('"', "");
    let short: String = clean.chars().take(28).collect();
    if clean.chars().count() > 28 { format!("{short}…") } else { short }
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
        for step in &plan.steps {
            let mark = match step.status.as_str() { "completed" => "✓", "in_progress" => "●", "blocked" => "!", _ => "○" };
            let ev = if step.evidence_ids.is_empty() { String::new() } else { format!(" [{}]", step.evidence_ids.join(",")) };
            let line = ui.text(format_args!("{mark} {}{ev}", step.content)).text_sm();
            if step.status == "completed" { let _ = line.muted(); }
        }
    });
}
