//! 右侧面板 2（AI 助手，接入 `SessionStore`）与面板 3（PDF 批注与独立笔记）。

use crate::markdown::render_markdown;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

/// 渲染面板 2：AI 助手（历史会话、消息流、权限模式、模型标签与输入发送区）。
pub(crate) fn render_ai_panel(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_ai_header(ui, state, palette, actions);
    if state.agent.history_open {
        render_ai_history_list(ui, state, palette, actions);
    }
    render_ai_messages(ui, state, palette);
    render_ai_composer(ui, state, palette, actions);
}

/// 渲染 AI 助手顶栏（当前会话名、历史会话切换与新建会话）。
fn render_ai_header(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let active_title = state
        .agent
        .active_session_id
        .as_ref()
        .and_then(|id| state.agent.sessions.iter().find(|s| &s.id == id))
        .map(|s| s.title.as_str())
        .unwrap_or("AI 调研助手");
    ui.row()
        .w_fill()
        .px(10)
        .py(8)
        .gap(6)
        .items_center()
        .bg(palette.surface_2)
        .border(1, border)
        .children(|ui| {
            ui.icon(IconName::Sparkle).size(14).text_color(palette.accent_text);
            ui.text(active_title).font_semibold().truncate();
            ui.spacer();
            if ui.button("历史会话").icon(IconName::History).icon_only().ghost().small().tooltip("历史会话").clicked() {
                state.agent.history_open = !state.agent.history_open;
            }
            if ui.button("新建会话").icon(IconName::Plus).icon_only().ghost().small().tooltip("新建会话").clicked() {
                actions.push(UiAction::CreateAgentSession);
            }
        });
}

/// 渲染可折叠历史会话索引列表。
fn render_ai_history_list(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w_fill().p(8).gap(4).bg(palette.page_bg).border(1, border).children(|ui| {
        ui.text(format_args!("会话存档 ({})", state.agent.sessions.len())).text_sm().muted();
        for sess in state.agent.sessions.iter().take(6) {
            let selected = state.agent.active_session_id.as_deref() == Some(sess.id.as_str());
            let label = format!("{} ({}条)", sess.title, sess.msg_count);
            let btn = if selected { ui.button(&label).primary().small() } else { ui.button(&label).ghost().small() };
            if btn.w_fill().clicked() {
                actions.push(UiAction::SelectAgentSession(sess.id.clone()));
                state.agent.history_open = false;
            }
        }
    });
}

/// 渲染 AI 当前会话消息气泡流。
fn render_ai_messages(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    ui.scroll().fill().p(10).gap(8).children(|ui| {
        if state.agent.messages.is_empty() {
            ui.column().w_fill().p(10).gap(4).rounded(8).bg(palette.surface_2).children(|ui| {
                ui.text("AI 文献调研工作台就绪").font_semibold();
                ui.text("可针对当前选中文献提问方法对比、引文脉络或生成读书卡片，所有对话自动落盘到 SessionStore。").text_sm().muted();
            });
            return;
        }
        for msg in &state.agent.messages {
            let is_user = msg.role == "user";
            let bg = if is_user { palette.accent_soft } else { palette.surface_2 };
            let role_lbl = if is_user { "研究者" } else { "AI 助手" };
            ui.column().w_fill().p(8).gap(3).rounded(8).bg(bg).border(1, border).children(|ui| {
                ui.text(role_lbl).text_sm().font_semibold().text_color(if is_user { palette.accent_text } else { palette.text_secondary });
                render_markdown(ui, &msg.content, palette);
            });
        }
    });
}

/// 渲染 AI 多模态附件胶囊、权限模式、模型状态与底部输入发送栏（支持图片/txt/md/pdf）。
fn render_ai_composer(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let dropped = ui.dropped_files().to_vec();
    if !dropped.is_empty() {
        let paths = dropped.into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
        actions.push(UiAction::AttachAgentPaths(paths));
    }
    ui.column().w_fill().p(10).gap(6).bg(palette.surface_2).border(1, border).children(|ui| {
        if !state.agent.pending_attachments.is_empty() {
            ui.flow().w_fill().gap(4).children(|ui| {
                for (idx, att) in state.agent.pending_attachments.iter().enumerate() {
                    let label = format!("[{}] {} ({})", att.kind, att.name, att.size_label);
                    if ui.badge(&label).primary().closable().closed() {
                        actions.push(UiAction::RemovePendingAgentAttachment(idx));
                    }
                }
            });
        }
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            if ui
                .button("附件")
                .icon(IconName::Paperclip)
                .icon_only()
                .outline()
                .small()
                .tooltip("添加图片 (PNG/JPG/WebP) 或文本 (TXT/MD/PDF)")
                .clicked()
            {
                actions.push(UiAction::RequestAgentAttachmentDialog);
            }
            if ui.button(&state.agent.permission_mode).outline().small().tooltip("点击切换权限模式").clicked() {
                actions.push(UiAction::CycleAgentPermissionMode);
            }
            ui.spacer();
            ui.row().px(6).py(2).rounded(999).bg(palette.accent_soft).children(|ui| {
                ui.text(&state.agent.model_name).text_sm().text_color(palette.accent_text);
            });
        });
        let resp = ui
            .text_input(&mut state.agent.draft_input)
            .placeholder("提问，或点左侧附件按钮 / 拖入图片、txt、md…")
            .w_fill()
            .small()
            .response();
        let has_payload = !state.agent.draft_input.trim().is_empty() || !state.agent.pending_attachments.is_empty();
        let send = ui.button("发送").icon(IconName::Send).primary().small().w_fill().clicked() || resp.submitted();
        if send && has_payload {
            let prompt = state.agent.draft_input.trim().to_owned();
            state.agent.draft_input.clear();
            actions.push(UiAction::SendAgentPrompt(prompt));
        }
    });
}

/// 渲染面板 3：当前文献 PDF 批注与关联独立笔记（支持新增并真实持久化）。
pub(crate) fn render_annotations_notes_panel(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.row()
        .w_fill()
        .px(10)
        .py(8)
        .gap(6)
        .items_center()
        .bg(palette.surface_2)
        .border(1, border)
        .children(|ui| {
            ui.icon(IconName::PenTool).size(14).text_color(palette.accent_text);
            ui.text("批注与笔记").font_semibold();
            ui.spacer();
            let count = state.selected_paper().map_or(0, |p| p.annotations.len()) + state.selected_paper_notes.len();
            ui.text(format_args!("{count} 条")).text_sm().muted();
        });
    let Some(paper) = state.selected_paper().cloned() else {
        ui.column().fill().center().p(20).children(|ui| {
            ui.text("请先选择一篇文献查看批注与笔记。").text_sm().muted();
        });
        return;
    };
    ui.scroll().fill().p(10).gap(10).children(|ui| {
        render_annotations_list(ui, &paper.annotations, palette);
        ui.separator();
        render_notes_list_and_creator(ui, state, &paper.id, palette, actions);
    });
}

/// 渲染 PDF 高亮/下划线批注卡片列表。
fn render_annotations_list(
    ui: &mut Ui<'_>,
    annotations: &[crate::state_types::PaperAnnotationView],
    palette: &UiPalette,
) {
    ui.text(format_args!("PDF 批注 ({})", annotations.len())).text_sm().font_semibold().muted();
    if annotations.is_empty() {
        ui.text("当前文献暂无 PDF 高亮或批注。").text_sm().muted();
        return;
    }
    for ann in annotations {
        let stripe = Color::hex(ann.color_hex);
        ui.row().w_fill().gap(8).p(8).rounded(8).bg(palette.surface_2).children(|ui| {
            ui.column().w(4).h_fill().rounded(2).bg(stripe);
            ui.column().w_fill().gap(3).children(|ui| {
                ui.text(format_args!("{} · {}", ann.page_label, ann.kind)).text_sm().muted();
                ui.text(&ann.text).text_sm();
                if !ann.comment.is_empty() {
                    ui.text(&ann.comment).text_sm().text_color(palette.accent_text);
                }
            });
        });
    }
}

/// 渲染独立笔记列表与新增笔记表单。
fn render_notes_list_and_creator(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper_id: &litboard_types::PaperId,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.text(format_args!("关联笔记 ({})", state.selected_paper_notes.len())).text_sm().font_semibold().muted();
    for note in &state.selected_paper_notes {
        ui.column().w_fill().p(8).gap(3).rounded(8).bg(palette.page_bg).border(1, border).children(|ui| {
            ui.text(&note.title).text_sm().font_semibold();
            render_markdown(ui, &note.content, palette);
        });
    }
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.text("新增关联笔记").text_sm().font_semibold();
        ui.text_input(&mut state.new_note_title).placeholder("笔记标题（如：方法复现记录）").w_fill().small();
        ui.textarea(&mut state.new_note_content).placeholder("输入 Markdown 笔记内容…").w_fill().multiline(3);
        if ui.button("保存笔记").icon(IconName::Save).primary().small().w_fill().clicked()
            && !state.new_note_content.trim().is_empty()
        {
            let title = if state.new_note_title.trim().is_empty() {
                "阅读笔记".to_owned()
            } else {
                state.new_note_title.trim().to_owned()
            };
            actions.push(UiAction::CreateNote {
                paper_id: paper_id.clone(),
                title,
                content: state.new_note_content.trim().to_owned(),
            });
            state.new_note_title.clear();
            state.new_note_content.clear();
        }
    });
}
