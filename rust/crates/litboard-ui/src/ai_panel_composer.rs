//! AI 助手面板底部组件：待审批写入确认条、服务商/模型快捷切换器与多模态输入发送/停止栏。

use crate::ai_state::{
    AgentAction, AgentApprovalView, AgentGraphSummaryView, AgentPlanView, AgentToolCallView,
};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染写入类工具待确认审批条（「批准本次」/「拒绝」）。
pub(crate) fn render_approval_bar(
    ui: &mut Ui<'_>,
    approval: &AgentApprovalView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().accent;
    ui.column().w_fill().p(9).gap(6).bg(palette.amber_soft).border(1, border).children(|ui| {
        ui.row().gap(6).items_center().children(|ui| {
            ui.icon(IconName::Shield).size(14).text_color(palette.amber_text);
            ui.text(format_args!("待审批写入：{}", approval.tool))
                .text_sm()
                .font_semibold()
                .text_color(palette.amber_text);
        });
        ui.text(&approval.summary).text_sm();
        ui.row().w_fill().gap(6).justify_end().children(|ui| {
            if ui.button("拒绝").icon(IconName::Close).outline().small().clicked() {
                actions.push(UiAction::Agent(AgentAction::DenyToolCall(approval.id.clone())));
            }
            if ui.button("批准本次").icon(IconName::Check).primary().small().clicked() {
                actions.push(UiAction::Agent(AgentAction::ApproveToolCall(approval.id.clone())));
            }
        });
    });
}

/// 渲染服务商/模型预设快捷切换与自定义端点/密钥配置面板。
pub(crate) fn render_provider_picker(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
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
            let btn = if idx == active_idx { ui.button(&preset.label).primary().small() } else { ui.button(&preset.label).ghost().small() };
            if btn.w_fill().clicked() {
                actions.push(UiAction::Agent(AgentAction::SelectProviderPreset(idx)));
                state.agent.provider_picker_open = false;
            }
        }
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

/// 渲染底部输入区：多模态附件胶囊、控制条、模型/推理切换、Token 统计与发送/停止按钮。
pub(crate) fn render_ai_composer(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let dropped = ui.dropped_files().to_vec();
    if !dropped.is_empty() {
        actions.push(UiAction::AttachAgentPaths(dropped.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()));
    }
    ui.column().w_fill().p(9).gap(6).bg(palette.surface_2).border(1, border).children(|ui| {
        render_pending_attachment_chips(ui, state, actions);
        render_composer_controls(ui, state, actions);
        render_composer_input_and_submit(ui, state, actions);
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

/// 渲染提问输入框与发送/停止切换按钮。
fn render_composer_input_and_submit(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let resp = ui.text_input(&mut state.agent.draft_input).placeholder("向 AI 提问，或拖入图片/TXT/MD/PDF…").w_fill().small().response();
    let has_payload = !state.agent.draft_input.trim().is_empty() || !state.agent.pending_attachments.is_empty();
    if state.agent.is_streaming {
        if ui.button("停止生成").icon(IconName::Stop).danger().small().w_fill().clicked() {
            actions.push(UiAction::Agent(AgentAction::StopGeneration));
        }
    } else if (ui.button("发送").icon(IconName::Send).primary().small().w_fill().clicked() || resp.submitted()) && has_payload {
        let prompt = state.agent.draft_input.trim().to_owned();
        state.agent.draft_input.clear();
        actions.push(UiAction::SendAgentPrompt(prompt));
    }
}

/// 渲染输入区上方的两行紧凑控制条（附件/权限/压缩/Token 与 模型/推理强度）。
fn render_composer_controls(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        if ui.button("附件").icon(IconName::Paperclip).icon_only().outline().small().tooltip("上传图片/TXT/MD/PDF").clicked() {
            actions.push(UiAction::RequestAgentAttachmentDialog);
        }
        if ui.button(&state.agent.permission_mode).outline().small().tooltip("切换权限档位").clicked() {
            actions.push(UiAction::CycleAgentPermissionMode);
        }
        if ui.button("压缩").icon(IconName::Layers).icon_only().outline().small().tooltip("压缩上下文（原文保留在历史存档）").clicked() {
            actions.push(UiAction::Agent(AgentAction::CompactContext));
        }
        ui.spacer();
        ui.text(format_token_count(state.agent.total_tokens)).text_sm().muted();
    });
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let model_btn = format!("{} · {} ▾", state.agent.provider_label, state.agent.model_name);
        if ui.button(&model_btn).ghost().small().tooltip("切换服务商与模型").clicked() {
            state.agent.provider_picker_open = !state.agent.provider_picker_open;
        }
        ui.spacer();
        let effort_btn = format!("推理：{}", state.agent.reasoning_effort.label());
        if ui.button(&effort_btn).outline().small().tooltip("切换推理强度：默认 / 低 / 中 / 高").clicked() {
            actions.push(UiAction::Agent(AgentAction::CycleReasoningEffort));
        }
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

/// 渲染可折叠的模型推理过程区块。
pub(crate) fn render_collapsible_reasoning(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    key: usize,
    reasoning: &str,
    palette: &UiPalette,
) {
    let open = state.agent.expanded_reasoning_ids.contains(&key);
    let label = if open { "▾ 隐藏思考过程" } else { "▸ 展开思考过程" };
    if ui.button(label).ghost().small().clicked() {
        if open { state.agent.expanded_reasoning_ids.remove(&key); } else { state.agent.expanded_reasoning_ids.insert(key); }
    }
    if open {
        ui.column().w_fill().p(6).rounded(6).bg(palette.page_bg).children(|ui| {
            ui.text(reasoning).text_sm().muted();
        });
    }
}

/// 渲染单个可折叠的工具调用卡片（显示名称、状态、参数与结果摘要）。
pub(crate) fn render_tool_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    tool: &AgentToolCallView,
    palette: &UiPalette,
) {
    let border = ui.theme().border;
    let open = state.agent.expanded_tool_ids.contains(&tool.id);
    let head = format!("{} {} · {}", if open { "▾" } else { "▸" }, tool.name, if tool.finished { "已完成" } else { "执行中…" });
    ui.column().w_fill().p(6).gap(3).rounded(6).bg(palette.page_bg).border(1, border).children(|ui| {
        if ui.button(&head).icon(IconName::Wrench).ghost().small().w_fill().clicked() {
            if open { state.agent.expanded_tool_ids.remove(&tool.id); } else { state.agent.expanded_tool_ids.insert(tool.id.clone()); }
        }
        if open {
            if !tool.args.is_empty() {
                ui.text(format_args!("参数：{}", tool.args)).text_sm().mono().muted();
            }
            if !tool.summary.is_empty() {
                ui.text(format_args!("结果：{}", tool.summary)).text_sm();
            }
        }
    });
}

/// 渲染可折叠的调研任务计划进度条（对齐发布版 `#agent-plan` + `[cN]` 证据徽标）。
pub(crate) fn render_plan_progress_bar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    plan: &AgentPlanView,
    palette: &UiPalette,
) {
    let border = ui.theme().border;
    let done = plan.steps.iter().filter(|s| s.status == "completed").count();
    ui.column().w_fill().px(9).py(7).gap(4).bg(palette.page_bg).border(1, border).children(|ui| {
        let (_, head) = ui.row().w_fill().gap(6).items_center().children_with_response(|ui| {
            ui.icon(IconName::Checklist).size(13).text_color(palette.accent_text);
            ui.text(format_args!("{} 调研计划 · {}", if state.agent.plan_collapsed { "▸" } else { "▾" }, plan.goal))
                .text_sm().font_semibold().truncate();
            ui.spacer();
            ui.text(format_args!("{done}/{}", plan.steps.len())).text_sm().text_color(palette.accent_text).font_semibold();
        });
        if head.clicked() {
            state.agent.plan_collapsed = !state.agent.plan_collapsed;
        }
        if state.agent.plan_collapsed { return; }
        for step in &plan.steps {
            let mark = match step.status.as_str() { "completed" => "✓", "in_progress" => "●", "blocked" => "!", _ => "○" };
            let ev = if step.evidence_ids.is_empty() { String::new() } else { format!(" [{}]", step.evidence_ids.join(",")) };
            let line = ui.text(format_args!("{mark} {}{ev}", step.content)).text_sm();
            if step.status == "completed" { let _ = line.muted(); }
        }
    });
}

/// 渲染引文网络就绪摘要卡（展示节点/社区数与一键打开纯 Rust 三栏引文图入口）。
pub(crate) fn render_graph_summary_bar(
    ui: &mut Ui<'_>,
    summary: &AgentGraphSummaryView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.row().w_fill().px(9).py(6).gap(6).items_center().bg(palette.accent_soft).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(13).text_color(palette.accent_text);
        ui.text(format_args!("引文图：{} 节点 · {} 边 · {} 社区", summary.node_count, summary.edge_count, summary.community_count))
            .text_sm().text_color(palette.accent_text).truncate();
        ui.spacer();
        if ui.button("打开图谱").primary().small().clicked() {
            actions.push(UiAction::Agent(AgentAction::OpenCitationGraph));
        }
    });
}
