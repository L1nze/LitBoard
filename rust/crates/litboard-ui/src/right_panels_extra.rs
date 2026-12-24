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
            ui.text(palette.t("请先选择一篇文献查看批注与本篇笔记。", "Select a paper to see its annotations and notes.")).text_sm().muted();
            if ui.button(palette.t("查看跨文献主题笔记", "View topic notes")).outline().small().clicked() {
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
            ui.text(palette.t("批注与笔记", "Annotations and notes")).font_semibold();
            ui.spacer();
            if stale_count > 0 { ui.badge(format!("{stale_count} {}", palette.t("处待同步", "pending"))).primary(); }
        });
        ui.row().w_fill().gap(4).children(|ui| {
            let b0 = if state.agent.notes_extra.active_tab == 0 { ui.button(palette.t("本篇笔记", "Paper notes")).primary().small() } else { ui.button(palette.t("本篇笔记", "Paper notes")).ghost().small() };
            if b0.clicked() { state.agent.notes_extra.active_tab = 0; }
            let topic_lbl = format!("{} ({topic_count})", palette.t("主题笔记", "Topics"));
            let b1 = if state.agent.notes_extra.active_tab == 1 { ui.button(&topic_lbl).primary().small() } else { ui.button(&topic_lbl).ghost().small() };
            if b1.clicked() { state.agent.notes_extra.active_tab = 1; }
        });
    });
}

/// 渲染 PDF/EPUB 高亮与批注卡片列表。
fn render_annotations_list(ui: &mut Ui<'_>, annotations: &[crate::state_types::PaperAnnotationView], palette: &UiPalette) {
    ui.text(format_args!("{} ({})", palette.t("阅读批注", "Annotations"), annotations.len())).text_sm().font_semibold().muted();
    if annotations.is_empty() {
        ui.text(palette.t("当前文献暂无 PDF / EPUB 高亮或批注。", "No PDF or EPUB annotations for this paper.")).text_sm().muted();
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
    ui.text(format_args!("{} ({})", palette.t("本篇关联笔记", "Paper notes"), notes.len())).text_sm().font_semibold().muted();
    for note in &notes {
        render_note_card(ui, state, (Some(paper_id), &note.id), &note.title, (&note.content, note.legacy_html), palette, actions);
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
            render_note_card(ui, state, (None, &sel.id), &sel.title, (&sel.content, sel.legacy_html), palette, actions);
        } else {
            ui.text(palette.t("暂无跨文献主题笔记，可在下方创建综合综述或对比笔记。", "Create a topic note below to review or compare papers.")).text_sm().muted();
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
    ui.text(format_args!("{} ({})", palette.t("跨文献主题笔记", "Topic notes"), topics.len())).text_sm().font_semibold().muted();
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
    (paper_id, note_id): (Option<&litboard_types::PaperId>, &str),
    title: &str,
    (content, legacy_html): (&str, bool),
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let is_editing = state.agent.notes_extra.editing_note_id.as_deref() == Some(note_id);
    let stale: Vec<StaleExcerptItemView> = state.agent.notes_extra.stale_items.iter()
        .filter(|s| s.note_id == note_id).cloned().collect();
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.page_bg).border(1, border).children(|ui| {
        render_note_header(ui, (paper_id, note_id), title, is_editing, palette, actions);
        if !stale.is_empty() { render_stale_excerpt_banner(ui, &stale, palette, actions); }
        if is_editing {
            if legacy_html { crate::markdown::legacy_note_notice(ui); }
            render_note_inline_editor(ui, state, palette, actions);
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
            let badge = if deleted { palette.t("来源已删除", "Source deleted") } else { palette.t("来源已更新", "Source updated") };
            ui.column().w_fill().gap(3).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.badge(badge);
                    let short: String = item.preview.chars().take(24).collect();
                    let ell = if item.preview.chars().count() > 24 { "…" } else { "" };
                    ui.text(format_args!("{short}{ell}")).text_sm().muted().truncate();
                });
                render_stale_item_actions(ui, item, deleted, palette, actions);
            });
        }
    });
}

/// 渲染单条过期摘录的操作按钮行（采用更新 / 保留 / 移除摘录 / ↩ 定位原文）。
fn render_stale_item_actions(ui: &mut Ui<'_>, item: &StaleExcerptItemView, deleted: bool, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).children(|ui| {
        if deleted {
            if ui.button(palette.t("移除摘录", "Remove excerpt")).danger().small().clicked() {
                actions.push(UiAction::Agent(AgentAction::RemoveStaleExcerpt { note_id: item.note_id.clone(), annotation_id: item.annotation_id.clone() }));
            }
        } else {
            if ui.button(palette.t("采用更新", "Update")).primary().small().clicked() {
                actions.push(UiAction::Agent(AgentAction::AdoptStaleExcerpt { note_id: item.note_id.clone(), annotation_id: item.annotation_id.clone() }));
            }
            if ui.button(palette.t("保留", "Keep")).outline().small().clicked() {
                actions.push(UiAction::Agent(AgentAction::KeepStaleExcerpt { note_id: item.note_id.clone(), annotation_id: item.annotation_id.clone() }));
            }
        }
        if !item.locate_url.is_empty() && ui.button(palette.t("↩ 定位原文", "↩ Source")).ghost().small().clicked() {
            actions.push(UiAction::Agent(AgentAction::JumpToLitboardLink(item.locate_url.clone())));
        }
    });
}

/// 渲染笔记行内 Markdown 编辑器与保存/取消按钮。
fn render_note_inline_editor(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let panel = &mut state.agent.notes_extra;
    let title = ui.text_input(&mut panel.editing_title).placeholder(palette.t("笔记标题…", "Note title…")).w_fill().small().response();
    let body = ui.textarea(&mut panel.editing_content).placeholder(palette.t("编辑 Markdown 正文…", "Edit Markdown…")).w_fill().multiline(5).response();
    state.reader_workbench.inline_text_focused |= title.focused() || title.lost_focus() || body.focused() || body.lost_focus();
    if title.changed() || body.changed() { state.reader_workbench.note_input_at = Some(std::time::Instant::now()); }
    if let Some(problem) = &panel.editing_problem { ui.text(problem).text_sm().text_color(palette.amber_text); }
    ui.row().w_fill().gap(6).children(|ui| {
        if ui.button(palette.t("保存修改", "Save changes")).icon(IconName::Save).primary().small().clicked() {
            actions.push(UiAction::SaveNoteDrafts);
        }
        if ui.button(palette.t("取消", "Cancel")).ghost().small().clicked() {
            panel.editing_note_id = None;
            panel.editing_base = None;
            panel.editing_attempted = None;
            panel.editing_problem = None;
        }
    });
}

/// 渲染「新增关联笔记」表单（归属当前选中文献）。
fn render_new_paper_note_form(ui: &mut Ui<'_>, state: &mut UiViewState, paper_id: &litboard_types::PaperId, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if state.new_note_paper_id.as_ref() != Some(paper_id) && !state.new_note_content.trim().is_empty() {
        ui.text(palette.t("另一篇文献仍有未保存的笔记草稿。", "Another paper has an unsaved note draft.")).text_sm().text_color(palette.amber_text);
        if ui.button(palette.t("保存原文献的笔记", "Save note for original paper")).outline().small().clicked() {
            actions.push(UiAction::Agent(AgentAction::SaveNewPaperNote));
        }
        return;
    }
    if state.new_note_paper_id.as_ref() != Some(paper_id) {
        state.new_note_paper_id = Some(paper_id.clone());
        state.new_note_title.clear();
    }
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.text(palette.t("新增关联笔记", "New paper note")).text_sm().font_semibold();
        let title = ui.text_input(&mut state.new_note_title).placeholder(palette.t("笔记标题（如：方法复现记录）", "Note title (e.g. Replication)")).w_fill().small().response();
        let body = ui.textarea(&mut state.new_note_content).placeholder(palette.t("输入 Markdown 笔记内容…", "Write in Markdown…")).w_fill().multiline(3).response();
        state.reader_workbench.inline_text_focused |= title.focused() || title.lost_focus() || body.focused() || body.lost_focus();
        if ui.button(palette.t("保存笔记", "Save note")).icon(IconName::Save).primary().small().w_fill()
            .disabled(state.new_note_content.trim().is_empty()).clicked() {
            actions.push(UiAction::Agent(AgentAction::SaveNewPaperNote));
        }
    });
}

/// 渲染「新建跨文献主题笔记」表单（`paper_id = ""`）。
fn render_new_topic_note_form(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).children(|ui| {
        ui.text(palette.t("新建主题笔记（跨文献）", "New topic note")).text_sm().font_semibold();
        ui.text_input(&mut state.agent.notes_extra.new_topic_title).placeholder(palette.t("主题标题（如：多模态检索综述）", "Topic title (e.g. Multimodal search)")).w_fill().small();
        ui.textarea(&mut state.agent.notes_extra.new_topic_content).placeholder(palette.t("输入跨文献 Markdown 笔记…", "Write a topic note in Markdown…")).w_fill().multiline(3);
        if ui.button(palette.t("创建主题笔记", "Create topic note")).icon(IconName::Plus).primary().small().w_fill().clicked()
            && (!state.agent.notes_extra.new_topic_title.trim().is_empty() || !state.agent.notes_extra.new_topic_content.trim().is_empty())
        {
            let title = std::mem::take(&mut state.agent.notes_extra.new_topic_title);
            let content = std::mem::take(&mut state.agent.notes_extra.new_topic_content);
            actions.push(UiAction::Agent(AgentAction::CreateTopicNote { title, content }));
        }
    });
}

/// 切换笔记编辑状态或删除笔记。
fn render_note_header(ui: &mut Ui<'_>, (paper_id, note_id): (Option<&litboard_types::PaperId>, &str), title: &str,
    is_editing: bool, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text(title).text_sm().font_semibold().truncate();
        ui.spacer();
        crate::right_panel::note_open_actions(ui, palette, paper_id, note_id, actions);
        if ui.button(if is_editing { palette.t("预览", "Preview") } else { palette.t("编辑", "Edit") }).ghost().small().clicked() {
            if is_editing {
                actions.push(UiAction::Agent(AgentAction::FinishInlineNoteEdit));
            } else {
                actions.push(UiAction::Agent(AgentAction::BeginInlineNoteEdit { paper_id: paper_id.cloned(), note_id: note_id.to_owned() }));
            }
        }
        if ui.button(palette.t("删除", "Delete")).icon(IconName::Trash).icon_only().ghost().small().tooltip(palette.t("删除该笔记", "Delete this note")).clicked() {
            actions.push(UiAction::Agent(AgentAction::DeleteNote(note_id.to_owned())));
        }
    });
}
