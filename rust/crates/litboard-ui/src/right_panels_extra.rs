//! 右侧面板 2（委托 `ai_panel`）与面板 3（PDF/EPUB 批注、本篇笔记、跨文献主题笔记与过期摘录同步）。

pub(crate) use crate::ai_panel::render_ai_panel;

use crate::ai_state::{AgentAction, StaleExcerptItemView, TopicNoteItemView};
use crate::markdown::render_markdown_interactive;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, IconName, Ui};

/// 渲染面板 3：支持「本篇笔记 / 主题笔记」切换、过期摘录同步横幅与 `↩ 定位原文` 回链跳转。
pub(crate) fn render_annotations_notes_panel(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let current_pid = state.selected_paper().map(|p| p.id.as_str().to_owned());
    if !state.agent.notes_extra.synced || state.agent.notes_extra.synced_paper_id != current_pid {
        actions.push(UiAction::Agent(AgentAction::SyncAdvancedNotes));
    }
    render_panel_header(ui, state, palette);
    if state.agent.notes_extra.active_tab == 1 {
        render_topic_notes_tab(ui, state, palette, actions);
        return;
    }
    let Some(paper) = state.selected_paper().cloned() else {
        ui.column().fill().center().p(20).gap(8).children(|ui| {
            ui.text("请先选择一篇文献查看批注与本篇笔记。").text_sm().muted();
            if ui.button("查看跨文献主题笔记").outline().small().clicked() {
                state.agent.notes_extra.active_tab = 1;
            }
        });
        return;
    };
    ui.scroll().fill().p(10).gap(10).children(|ui| {
        render_annotations_list(ui, &paper.annotations, palette);
        ui.separator();
        render_paper_notes_section(ui, state, &paper.id, palette, actions);
    });
}

/// 渲染顶栏标题与「本篇笔记 / 主题笔记」页签切换按钮。
fn render_panel_header(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    let topic_count = state.agent.notes_extra.topic_notes.len();
    let stale_count = state.agent.notes_extra.stale_items.len();
    ui.column().w_fill().px(10).py(7).gap(6).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.icon(IconName::PenTool).size(14).text_color(palette.accent_text);
            ui.text("批注与笔记").font_semibold();
            ui.spacer();
            if stale_count > 0 { ui.badge(format!("{stale_count} 处待同步")).primary(); }
        });
        ui.row().w_fill().gap(4).children(|ui| {
            let b0 = if state.agent.notes_extra.active_tab == 0 { ui.button("本篇笔记").primary().small() } else { ui.button("本篇笔记").ghost().small() };
            if b0.clicked() { state.agent.notes_extra.active_tab = 0; }
            let topic_lbl = format!("主题笔记 ({topic_count})");
            let b1 = if state.agent.notes_extra.active_tab == 1 { ui.button(&topic_lbl).primary().small() } else { ui.button(&topic_lbl).ghost().small() };
            if b1.clicked() { state.agent.notes_extra.active_tab = 1; }
        });
    });
}

/// 渲染 PDF/EPUB 高亮与批注卡片列表。
fn render_annotations_list(ui: &mut Ui<'_>, annotations: &[crate::state_types::PaperAnnotationView], palette: &UiPalette) {
    ui.text(format_args!("阅读批注 ({})", annotations.len())).text_sm().font_semibold().muted();
    if annotations.is_empty() {
        ui.text("当前文献暂无 PDF / EPUB 高亮或批注。").text_sm().muted();
        return;
    }
    for ann in annotations {
        let stripe = Color::hex(ann.color_hex);
        ui.row().w_fill().gap(8).p(8).rounded(8).bg(palette.surface_2).children(|ui| {
            ui.column().w(4).h_fill().rounded(2).bg(stripe);
            ui.column().w_fill().gap(3).children(|ui| {
                ui.text(format_args!("{} · {}", ann.page_label, ann.kind)).text_sm().muted();
                ui.text(&ann.text).text_sm().selectable();
                if !ann.comment.is_empty() { ui.text(&ann.comment).text_sm().text_color(palette.accent_text).selectable(); }
            });
        });
    }
}

/// 渲染本篇关联笔记（含过期摘录同步条、行内 Markdown 编辑与交互预览）及新增表单。
fn render_paper_notes_section(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper_id: &litboard_types::PaperId,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let notes = state.selected_paper_notes.clone();
    ui.text(format_args!("本篇关联笔记 ({})", notes.len())).text_sm().font_semibold().muted();
    for note in &notes {
        render_note_card(ui, state, &note.id, &note.title, &note.content, palette, actions);
    }
    render_new_paper_note_form(ui, state, paper_id, palette, actions);
}

/// 渲染跨文献「主题笔记」页签（`paper_id == ""` 列表、选中笔记预览/编辑、过期摘录条与新建表单）。
fn render_topic_notes_tab(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let topics = state.agent.notes_extra.topic_notes.clone();
    let active_id = state.agent.notes_extra.selected_topic_id.clone();
    ui.scroll().fill().p(10).gap(10).children(|ui| {
        render_topic_selector_list(ui, state, &topics, active_id.as_deref(), palette);
        if let Some(sel) = topics.iter().find(|t| active_id.as_deref() == Some(t.id.as_str())).or_else(|| topics.first()) {
            render_note_card(ui, state, &sel.id, &sel.title, &sel.content, palette, actions);
        } else {
            ui.text("暂无跨文献主题笔记，可在下方创建综合综述或对比笔记。").text_sm().muted();
        }
        ui.separator();
        render_new_topic_note_form(ui, state, palette, actions);
    });
}

/// 渲染跨文献主题笔记切换列表。
fn render_topic_selector_list(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    topics: &[TopicNoteItemView],
    active_id: Option<&str>,
    palette: &UiPalette,
) {
    if topics.is_empty() { return; }
    ui.text(format_args!("跨文献主题笔记 ({})", topics.len())).text_sm().font_semibold().muted();
    for item in topics {
        let active = active_id == Some(item.id.as_str());
        let bg = if active { palette.accent_soft } else { palette.surface_2 };
        let (_, row) = ui.row().w_fill().px(8).py(5).gap(6).items_center().rounded(6).bg(bg)
            .hover(|s| s.bg(palette.page_bg))
            .children_with_response(|ui| {
                ui.icon(IconName::FileText).size(12).text_color(if active { palette.accent_text } else { palette.text_secondary });
                let lbl = ui.text(&item.title).text_sm().truncate();
                if active { let _ = lbl.font_semibold().text_color(palette.accent_text); }
            });
        if row.hovered() { ui.set_cursor(CursorIcon::Pointer); }
        if row.clicked() { state.agent.notes_extra.selected_topic_id = Some(item.id.clone()); }
    }
}

/// 渲染单篇笔记卡片（含关联过期摘录横幅、Markdown 交互预览与行内编辑保存）。
fn render_note_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    note_id: &str,
    title: &str,
    content: &str,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let is_editing = state.agent.notes_extra.editing_note_id.as_deref() == Some(note_id);
    let stale: Vec<StaleExcerptItemView> = state.agent.notes_extra.stale_items.iter()
        .filter(|s| s.note_id == note_id).cloned().collect();
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.page_bg).border(1, border).children(|ui| {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            ui.text(title).text_sm().font_semibold().truncate();
            ui.spacer();
            if ui.button(if is_editing { "预览" } else { "编辑" }).ghost().small().clicked() {
                if is_editing {
                    state.agent.notes_extra.editing_note_id = None;
                } else {
                    state.agent.notes_extra.editing_note_id = Some(note_id.to_owned());
                    state.agent.notes_extra.editing_title = title.to_owned();
                    state.agent.notes_extra.editing_content = content.to_owned();
                }
            }
            if ui.button("删除").icon(IconName::Trash).icon_only().ghost().small().tooltip("删除该笔记").clicked() {
                actions.push(UiAction::Agent(AgentAction::DeleteNote(note_id.to_owned())));
            }
        });
        if !stale.is_empty() { render_stale_excerpt_banner(ui, &stale, palette, actions); }
        if is_editing {
            render_note_inline_editor(ui, state, note_id, actions);
        } else {
            render_markdown_interactive(ui, content, palette, actions);
        }
    });
}

/// 渲染单篇笔记的过期摘录横幅（`来源已更新` 采用更新/保留；`来源已删除` 移除摘录；附原文回链）。
fn render_stale_excerpt_banner(
    ui: &mut Ui<'_>,
    items: &[StaleExcerptItemView],
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w_fill().p(7).gap(5).rounded(7).bg(palette.amber_soft).border(1, border).children(|ui| {
        for item in items.iter().take(6) {
            let deleted = item.status == "deleted";
            let badge = if deleted { "来源已删除" } else { "来源已更新" };
            ui.column().w_fill().gap(3).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.badge(badge);
                    let short: String = item.preview.chars().take(24).collect();
                    let ell = if item.preview.chars().count() > 24 { "…" } else { "" };
                    ui.text(format_args!("{short}{ell}")).text_sm().muted().truncate();
                });
                render_stale_item_actions(ui, item, deleted, actions);
            });
        }
    });
}

/// 渲染单条过期摘录的操作按钮行（采用更新 / 保留 / 移除摘录 / ↩ 定位原文）。
fn render_stale_item_actions(ui: &mut Ui<'_>, item: &StaleExcerptItemView, deleted: bool, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).children(|ui| {
        if deleted {
            if ui.button("移除摘录").danger().small().clicked() {
                actions.push(UiAction::Agent(AgentAction::RemoveStaleExcerpt { note_id: item.note_id.clone(), annotation_id: item.annotation_id.clone() }));
            }
        } else {
            if ui.button("采用更新").primary().small().clicked() {
                actions.push(UiAction::Agent(AgentAction::AdoptStaleExcerpt { note_id: item.note_id.clone(), annotation_id: item.annotation_id.clone() }));
            }
            if ui.button("保留").outline().small().clicked() {
                actions.push(UiAction::Agent(AgentAction::KeepStaleExcerpt { note_id: item.note_id.clone(), annotation_id: item.annotation_id.clone() }));
            }
        }
        if !item.locate_url.is_empty() && ui.button("↩ 定位原文").ghost().small().clicked() {
            actions.push(UiAction::Agent(AgentAction::JumpToLitboardLink(item.locate_url.clone())));
        }
    });
}

/// 渲染笔记行内 Markdown 编辑器与保存/取消按钮。
fn render_note_inline_editor(ui: &mut Ui<'_>, state: &mut UiViewState, note_id: &str, actions: &mut Vec<UiAction>) {
    ui.text_input(&mut state.agent.notes_extra.editing_title).placeholder("笔记标题…").w_fill().small();
    ui.textarea(&mut state.agent.notes_extra.editing_content).placeholder("编辑 Markdown 正文…").w_fill().multiline(5);
    ui.row().w_fill().gap(6).children(|ui| {
        if ui.button("保存修改").icon(IconName::Save).primary().small().clicked() {
            actions.push(UiAction::Agent(AgentAction::UpdateNote {
                note_id: note_id.to_owned(),
                title: state.agent.notes_extra.editing_title.clone(),
                content: state.agent.notes_extra.editing_content.clone(),
            }));
        }
        if ui.button("取消").ghost().small().clicked() { state.agent.notes_extra.editing_note_id = None; }
    });
}

/// 渲染「新增关联笔记」表单（归属当前选中文献）。
fn render_new_paper_note_form(ui: &mut Ui<'_>, state: &mut UiViewState, paper_id: &litboard_types::PaperId, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.text("新增关联笔记").text_sm().font_semibold();
        ui.text_input(&mut state.new_note_title).placeholder("笔记标题（如：方法复现记录）").w_fill().small();
        ui.textarea(&mut state.new_note_content).placeholder("输入 Markdown 笔记内容…").w_fill().multiline(3);
        if ui.button("保存笔记").icon(IconName::Save).primary().small().w_fill().clicked()
            && !state.new_note_content.trim().is_empty()
        {
            let title = if state.new_note_title.trim().is_empty() { "阅读笔记".to_owned() } else { state.new_note_title.trim().to_owned() };
            actions.push(UiAction::CreateNote { paper_id: paper_id.clone(), title, content: state.new_note_content.trim().to_owned() });
            state.new_note_title.clear();
            state.new_note_content.clear();
        }
    });
}

/// 渲染「新建跨文献主题笔记」表单（`paper_id = ""`）。
fn render_new_topic_note_form(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.text("新建主题笔记（跨文献）").text_sm().font_semibold();
        ui.text_input(&mut state.agent.notes_extra.new_topic_title).placeholder("主题标题（如：多模态检索综述）").w_fill().small();
        ui.textarea(&mut state.agent.notes_extra.new_topic_content).placeholder("输入跨文献 Markdown 笔记…").w_fill().multiline(3);
        if ui.button("创建主题笔记").icon(IconName::Plus).primary().small().w_fill().clicked()
            && (!state.agent.notes_extra.new_topic_title.trim().is_empty() || !state.agent.notes_extra.new_topic_content.trim().is_empty())
        {
            let title = std::mem::take(&mut state.agent.notes_extra.new_topic_title);
            let content = std::mem::take(&mut state.agent.notes_extra.new_topic_content);
            actions.push(UiAction::Agent(AgentAction::CreateTopicNote { title, content }));
        }
    });
}
