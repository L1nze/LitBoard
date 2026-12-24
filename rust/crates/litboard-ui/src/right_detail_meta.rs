//! 右侧文献详情可选中/可复制元数据区、原地标签增删与原地 Markdown 阅读笔记编辑器（对齐发布版）。

use crate::markdown::render_markdown_interactive;
use crate::reader_types::ReaderAction;
use crate::right_panel::DetailSection;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::theme::{UiPalette, tag_tint};
use cpui::{IconName, Ui};

/// 在固定标题区显示和复制完整题名。
pub(crate) fn render_paper_title(
    ui: &mut Ui<'_>,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let height = (ui.window_size().1 * 0.30).clamp(60.0, 250.0);
    ui.row().w_fill().gap(4).items_start().children(|ui| {
        ui.scroll().w_fill().max_h(height).children(|ui| {
            ui.text(&paper.title).text_size(18).line_height(23).font_bold().selectable().w_fill().tooltip(&paper.title);
        });
        copy_value(ui, palette.t("复制标题", "Copy title"), &paper.title, actions);
    });
}

/// 渲染作者、出版信息及可复制的标识符。
pub(crate) fn render_paper_metadata(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    render_publication(ui, paper, palette);
    for (label, value, copy) in [
        ("DOI", &paper.doi, palette.t("复制 DOI", "Copy DOI")),
        ("bibkey", &paper.citekey, palette.t("复制 bibkey", "Copy citekey")),
    ] {
        if !value.trim().is_empty() { render_meta_row(ui, label, value, copy, palette, actions); }
    }
}

/// 显示作者及合并排版的期刊和年份。
fn render_publication(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette) {
    if !paper.authors.trim().is_empty() {
        ui.text(&paper.authors).line_height(19).selectable().w_fill();
    }
    let venue = paper.venue.trim();
    let publication = match (venue.is_empty(), paper.year) {
        (false, Some(year)) => format!("{venue} · {year}"),
        (true, Some(year)) => year.to_string(),
        (_, None) => venue.to_owned(),
    };
    if !publication.is_empty() {
        ui.text(publication).text_sm().line_height(18).selectable().w_fill().text_color(palette.text_secondary);
    }
}

/// 显示单行标识符、完整提示与复制。
fn render_meta_row(
    ui: &mut Ui<'_>,
    label: &str,
    value: &str,
    copy_label: &str,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let label_width = ui.theme().text_size(42);
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(label).text_sm().text_color(palette.text_secondary).w(label_width);
        ui.text(value).text_sm().mono().selectable().w_fill().truncate().tooltip(value);
        copy_value(ui, copy_label, value, actions);
    });
}

/// 统一右侧复制图标与命令。
fn copy_value(ui: &mut Ui<'_>, label: &str, value: &str, actions: &mut Vec<UiAction>) {
    if ui.button(label).icon(IconName::Copy).icon_only().ghost().small().tooltip(label).clicked() {
        actions.push(UiAction::Reader(ReaderAction::CopyText(value.to_owned())));
    }
}

/// 渲染标签和编辑入口。
pub(crate) fn render_inline_tags_block(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let section = DetailSection::Tags;
    let open = section.is_open(state);
    section.group(ui, |ui| {
        section.heading(ui, palette.t("标签", "Tags"), open, actions, |_, _| {});
        if open { render_tags_body(ui, state, paper, actions); }
    });
}

/// 展开时显示现有标签及添加表单。
fn render_tags_body(ui: &mut Ui<'_>, state: &mut UiViewState, paper: &PaperRowView, actions: &mut Vec<UiAction>) {
    let is_dark = state.theme_preset.is_dark();
    if !paper.tags.is_empty() {
        let width = ui.available_width() - ui.theme().text_size(36);
        ui.flow().w_fill().gap(4).children(|ui| {
            for tag in &paper.tags {
                let custom = state.tags.iter().find(|t| t.name == *tag).and_then(|t| t.color_hex);
                let (bg, fg) = tag_tint(tag, custom, is_dark);
                let label = crate::ai_panel_composer::fit_label(ui, tag, width);
                ui.row().pl(7).pr(3).py(1).gap(2).items_center().rounded(999).bg(bg).children(|ui| {
                    ui.text(label).text_sm().text_color(fg).selectable().tooltip(tag);
                    if ui.button("×").ghost().small().tooltip(format!("{}#{tag}", crate::research_view::t(state.language, "移除标签 ", "Remove tag "))).clicked() {
                        let next: Vec<String> = paper.tags.iter().filter(|t| *t != tag).cloned().collect();
                        actions.push(UiAction::SetPaperTags(paper.id.clone(), next));
                    }
                });
            }
        });
    }
    add_tag(ui, state, paper, actions);
}

/// 渲染摘要和阅读笔记。
pub(crate) fn render_inline_abstract_and_notes(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_abstract(ui, paper, palette, DetailSection::Abstract.is_open(state), actions);
    if state.selected_paper().is_some_and(|selected| selected.id == paper.id) {
        render_inline_notes_card(ui, state, paper, palette, actions);
    } else {
        render_focused_note(ui, paper, state.focused_primary_note.as_ref(), palette, DetailSection::Notes.is_open(state), actions);
    }
}

/// 预览阅读文献的笔记并提供独立编辑入口。
fn render_focused_note(
    ui: &mut Ui<'_>, paper: &PaperRowView, note: Option<&crate::PaperNoteView>,
    palette: &UiPalette, open: bool, actions: &mut Vec<UiAction>,
) {
    let section = DetailSection::Notes;
    section.group(ui, |ui| {
        section.heading(ui, palette.t("阅读笔记", "Notes"), open, actions, |ui, actions| {
            if let Some(note) = note {
                crate::right_panel::note_open_actions(ui, palette, Some(&paper.id), &note.id, actions);
            }
        });
        if !open { return; }
        if let Some(note) = note { render_markdown_interactive(ui, &note.content, palette, actions); }
        else { ui.text(palette.t("暂无阅读笔记", "No notes yet")).text_sm().muted(); }
    });
}

/// 渲染摘要正文与复制入口。
fn render_abstract(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette, open: bool, actions: &mut Vec<UiAction>) {
    let section = DetailSection::Abstract;
    let has_abstract = !paper.abstract_text.trim().is_empty();
    section.group(ui, |ui| {
        section.heading(ui, palette.t("摘要", "Abstract"), open, actions, |ui, actions| {
            if has_abstract { copy_value(ui, palette.t("复制摘要", "Copy abstract"), &paper.abstract_text, actions); }
        });
        if !open { return; }
        if has_abstract { ui.text(&paper.abstract_text).w_fill().line_height(19).selectable(); }
        else { ui.text(palette.t("暂无摘要", "No abstract")).text_sm().muted(); }
    });
}

/// 切换笔记编辑与预览。
fn render_inline_notes_card(
    ui: &mut Ui<'_>, state: &mut UiViewState, paper: &PaperRowView,
    palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let section = DetailSection::Notes;
    let open = section.is_open(state);
    let attached = state.reader_workbench.detail_notes_paper_id.as_ref() == Some(&paper.id);
    section.group(ui, |ui| {
        section.heading(ui, palette.t("阅读笔记", "Notes"), open, actions, |ui, actions| {
            if attached { render_note_heading_controls(ui, state, paper, palette, actions); }
        });
        if !open { return; }
        if !attached {
            ui.text(palette.t("另有未保存的阅读笔记，请先保存后切换。", "Save the previous note before switching.")).text_sm();
            if ui.button(palette.t("重试保存笔记", "Retry save")).clicked() { actions.push(UiAction::SaveNoteDrafts); }
            return;
        }
        if !state.notes_preview_mode { edit_notes(ui, state, actions); return; }
        let content = &state.reader_workbench.detail_notes_draft;
        if content.trim().is_empty() { ui.text(palette.t("暂无阅读笔记", "No notes yet")).text_sm().muted(); }
        else { render_markdown_interactive(ui, content, palette, actions); }
    });
}

/// 保留笔记窗口入口及编辑预览切换。
fn render_note_heading_controls(ui: &mut Ui<'_>, state: &mut UiViewState, paper: &PaperRowView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if let Some(note) = &state.reader_workbench.detail_note_id {
        crate::right_panel::note_open_actions(ui, palette, Some(&paper.id), note, actions);
    }
    let mut mode = usize::from(state.notes_preview_mode);
    if ui.segmented(&mut mode).small().children(|g| { g.item(0, palette.t("编辑", "Edit")); g.item(1, palette.t("预览", "Preview")); }) {
        state.notes_preview_mode = mode == 1;
    }
}

/// 编辑并保存阅读笔记。
fn edit_notes(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let wb = &mut state.reader_workbench;
    if state.selected_paper_notes.iter().any(|n| Some(&n.id) == wb.detail_note_id.as_ref() && n.legacy_html) {
        crate::markdown::legacy_note_notice(ui);
    }
    let ta = ui.textarea(&mut wb.detail_notes_draft).placeholder(crate::research_view::t(state.language, "使用 Markdown 直接记录研究问题与核心发现…", "Record research questions and findings in Markdown…")).w_fill().multiline(5).response();
    wb.inline_text_focused |= ta.focused() || ta.lost_focus();
    if ta.changed() { wb.note_input_at = Some(std::time::Instant::now()); }
    ui.row().w_fill().justify_end().children(|ui| {
        let dirty = wb.detail_notes_failed || wb.detail_notes_draft != wb.detail_notes_base;
        let label = if dirty { "保存笔记" } else { "已保存" };
        if ui.button(crate::research_view::t(state.language, label, if dirty { "Save notes" } else { "Saved" })).icon(IconName::Save).primary().small().disabled(!dirty).clicked() {
            actions.push(UiAction::SaveNoteDrafts);
        }
    });
}

/// 添加去重后的标签。
fn add_tag(ui: &mut Ui<'_>, state: &mut UiViewState, paper: &PaperRowView, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let inp = ui.text_input(&mut state.reader_workbench.detail_tag_input).placeholder(crate::research_view::t(state.language, "输入标签，回车添加…", "Enter a tag…")).w_fill().small().response();
        state.reader_workbench.inline_text_focused |= inp.focused();
        if (inp.submitted() || ui.button(crate::research_view::t(state.language, "+ 添加", "+ Add")).ghost().small().clicked()) && !state.reader_workbench.detail_tag_input.trim().is_empty() {
            let mut next = paper.tags.clone();
            for part in state.reader_workbench.detail_tag_input.split([',', '，', ';', '；']).map(str::trim).filter(|s| !s.is_empty()) {
                if !next.iter().any(|t| t.eq_ignore_ascii_case(part)) { next.push(part.to_owned()); }
            }
            state.reader_workbench.detail_tag_input.clear();
            actions.push(UiAction::SetPaperTags(paper.id.clone(), next));
        }
    });
}
