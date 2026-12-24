//! 阅读器内嵌笔记的编辑、预览、选择与导出。
use super::epub_action;
use crate::epub_reader::EpubAction;
use crate::markdown::render_markdown_interactive;
use crate::reader_types::{ReaderAction, ReaderTabView};
use crate::state::{UiAction, UiViewState};
use crate::state_types::PaperNoteView;
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

/// 渲染阅读器内嵌笔记及选择器。
pub(crate) fn render_embedded_note_panel(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let notes: Vec<_> = state.reader_workbench.reader_notes.iter()
        .filter(|n| n.paper_id.is_empty() || n.paper_id == tab.paper_id.as_str()).cloned().collect();
    let extra = &state.agent.notes_extra;
    if !extra.synced || extra.synced_reader_paper_id.as_deref() != Some(tab.paper_id.as_str()) {
        actions.push(UiAction::Agent(crate::ai_state::AgentAction::SyncAdvancedNotes));
    }
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        render_note_panel_header(ui, state, &notes, palette);
        if state.reader_workbench.note_new_open {
            render_new_note_inline_row(ui, state, tab, palette, actions);
        }
        render_note_selector_and_body(ui, state, &notes, palette, border, actions);
        crate::epub_reader::layout::render_stale(ui, state, palette, actions);
        if let Some(note) = notes.iter().find(|note| Some(&note.id) == state.reader_workbench.active_note_id.as_ref()) {
            render_note_exports(ui, tab, note, &state.reader_workbench.note_draft_content, palette, actions);
        }
    });
}

/// 导出所选笔记或复制当前 Markdown 正文。
fn render_note_exports(ui: &mut Ui<'_>, tab: &ReaderTabView, note: &PaperNoteView, content: &str,
    palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).flex_wrap().children(|ui| {
        if ui.button(palette.t("导出所选笔记", "Export selected note")).outline().small().clicked() {
            actions.push(if tab.kind == "EPUB" { epub_action(tab, EpubAction::RequestNoteExport(note.id.clone())) }
                else { UiAction::Reader(ReaderAction::RequestExportNoteDocx { tab_id: tab.id.clone() }) });
        }
        if ui.button(palette.t("复制 Markdown", "Copy Markdown")).ghost().small().clicked() {
            ui.copy_text(content);
        }
        let owner = (!note.paper_id.is_empty()).then_some(&tab.paper_id);
        crate::right_panel::note_open_actions(ui, palette, owner, &note.id, actions);
    });
}

/// 切换编辑和预览。
fn render_note_panel_header(
    ui: &mut Ui<'_>, state: &mut UiViewState, notes: &[PaperNoteView], palette: &UiPalette,
) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.icon(IconName::FileText).size(13).text_color(palette.accent_text);
        ui.text(format_args!("{} ({})", palette.t("笔记","Notes"), notes.len())).text_sm().font_semibold();
        ui.spacer();
        if ui.button(palette.t("+ 新建", "+ New")).ghost().small().clicked() {
            state.reader_workbench.note_new_open = !state.reader_workbench.note_new_open;
        }
        let mut mode = usize::from(state.reader_workbench.note_preview_mode);
        if ui.segmented(&mut mode).small().children(|g| { g.item(0, palette.t("编辑", "Edit")); g.item(1, palette.t("预览", "Preview")); }) {
            state.reader_workbench.note_preview_mode = mode == 1;
        }
    });
}

/// 渲染内嵌笔记面板的新建笔记标题输入行。
fn render_new_note_inline_row(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let resp = ui.text_input(&mut state.reader_workbench.note_new_title).placeholder(palette.t("新笔记标题…", "New note title…")).w_fill().small().response();
        state.reader_workbench.inline_text_focused |= resp.focused() || resp.lost_focus();
        let topic = ui.button(palette.t("主题笔记", "Topic note")).outline().small().clicked();
        if topic || resp.submitted() || ui.button(palette.t("创建", "Create")).primary().small().clicked() {
            let title = state.reader_workbench.note_new_title.trim();
            let title = if title.is_empty() && !topic { "阅读笔记" } else { title }.to_owned();
            actions.push(if topic {
                UiAction::Agent(crate::ai_state::AgentAction::CreateTopicNote { title, content: String::new() })
            } else if tab.kind == "EPUB" { epub_action(tab, EpubAction::CreateNote(title)) }
                else { UiAction::CreateNote { paper_id: tab.paper_id.clone(), title: title.clone(), content: format!("# {title}\n\n") } });
            state.reader_workbench.note_new_title.clear();
            state.reader_workbench.note_new_open = false;
        }
    });
}

/// 渲染多笔记选择器及正文。
fn render_note_selector_and_body(
    ui: &mut Ui<'_>, state: &mut UiViewState, notes: &[PaperNoteView],
    palette: &UiPalette, border: Color, actions: &mut Vec<UiAction>,
) {
    let wb = &state.reader_workbench;
    if let Some(id) = wb.active_note_id.as_ref()
        && !notes.iter().any(|n| &n.id == id)
        && (wb.note_draft_failed || wb.note_draft_content != wb.note_draft_base) {
        ui.text(palette.t("另有未保存的笔记，请先保存后切换。", "Save the previous note before switching.")).text_sm();
        if ui.button(palette.t("重试保存笔记", "Retry save")).clicked() { actions.push(UiAction::SaveNoteDrafts); }
        return;
    }
    if notes.is_empty() { ui.text(palette.t("当前文献暂无独立笔记，点击「+ 新建」开始记录。", "Choose + New to add a note.")).text_sm().muted(); return; }
    let Some(prev_id) = wb.active_note_id.clone() else { return };
    let opts = note_options(notes, palette);
    let mut active_id = prev_id.clone();
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let select = ui.select(&mut active_id, &opts).w_fill().small().response();
        if select.focused() || select.lost_focus() { state.reader_workbench.inline_text_focused = true; }
        let delete = palette.t("删除当前笔记（可撤销）", "Delete current note (can be undone)");
        if ui.button(delete).icon(IconName::Trash).icon_only().danger().ghost().small().tooltip(delete).clicked() {
            actions.push(UiAction::Agent(crate::ai_state::AgentAction::DeleteNote(prev_id.clone())));
        }
    });
    if active_id != prev_id { actions.push(UiAction::SelectWorkbenchNote(active_id)); }
    render_note_body(ui, state, palette, border, actions);
}

/// 显示笔记类别和原始标题。
fn note_options(notes: &[PaperNoteView], palette: &UiPalette) -> Vec<(String, String)> {
    notes.iter().map(|n| {
        let prefix = if n.paper_id.is_empty() { palette.t("主题", "Topic") } else { palette.t("本篇", "Paper") };
        let title = if n.title.is_empty() { palette.t("未命名笔记", "Untitled") } else { &n.title };
        (n.id.clone(), format!("{prefix} · {title}"))
    }).collect()
}

/// 显示内嵌笔记预览与定位链接。
fn render_note_body(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, border: Color, actions: &mut Vec<UiAction>) {
    let wb = &mut state.reader_workbench;
    if wb.note_preview_mode {
        ui.column().w_fill().p(8).rounded(7).bg(palette.card_bg).border(1, border).children(|ui| {
            render_markdown_interactive(ui, &wb.note_draft_content, palette, actions);
        });
    } else {
        if wb.reader_notes.iter().any(|n| Some(&n.id) == wb.active_note_id.as_ref() && n.legacy_html) {
            crate::markdown::legacy_note_notice_in(ui, palette.language);
        }
        let ta = ui.textarea(&mut wb.note_draft_content).placeholder(palette.t("输入 Markdown 笔记内容…", "Write a Markdown note…")).w_fill().multiline(4).response();
        wb.inline_text_focused |= ta.focused() || ta.lost_focus();
        if ta.changed() { wb.note_input_at = Some(std::time::Instant::now()); }
        ui.row().w_fill().justify_end().children(|ui| {
            if ui.button(palette.t("保存笔记", "Save note")).icon(IconName::Save).primary().small().clicked() {
                actions.push(UiAction::SaveNoteDrafts);
            }
        });
    }
}
