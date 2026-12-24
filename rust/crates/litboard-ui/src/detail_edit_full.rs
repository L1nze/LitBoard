//! 右侧文献详情完整 16 字段分组编辑表单（基础信息 + 可折叠扩展元数据）。

use crate::research_view::t;
use crate::state::{UiAction, UiViewState};
use cpui::{IconName, Ui};

/// 仅有控件输入变化时启动防抖。
macro_rules! track_form_input {
    ($state:ident, $widget:expr) => {
        if $widget.response().changed() {
            $state.paper_edit_input_at = Some(std::time::Instant::now());
        }
    };
}

/// 渲染完整 16 字段文献编辑表单（顶部基础字段 + 底部折叠扩展字段）。
pub(crate) fn render_full_edit_form(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    render_basic_fields(ui, state);
    render_more_metadata_toggle(ui, state);
    if state.edit_draft.more_expanded {
        render_extended_metadata_fields(ui, state);
    }
    ui.text(t(state.language, "标签（逗号分隔）", "Tags (comma-separated)")).text_sm().muted();
    track_form_input!(state, ui.text_input(&mut state.edit_draft.tags).w_fill().small());
    ui.text(t(state.language, "阅读笔记（Markdown）", "Reading notes (Markdown)")).text_sm().muted();
    let id = state.reader_workbench.edit_notes_base.as_ref().and_then(|(id, _)| id.as_ref());
    if state.selected_paper_notes.iter().chain(state.focused_primary_note.iter())
        .any(|n| Some(&n.id) == id && n.legacy_html) {
        crate::markdown::legacy_note_notice(ui);
    }
    track_form_input!(state, ui.textarea(&mut state.edit_draft.notes).w_fill().multiline(5));
    if ui.button(t(state.language, "保存全部修改", "Save all changes")).icon(IconName::Save).primary().small().w_fill().clicked() {
        actions.push(UiAction::SavePaperEdits(state.edit_draft.clone()));
    }
}

/// 渲染标题、作者、年份、期刊/会议与 DOI 基础字段。
fn render_basic_fields(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.text(t(state.language, "标题 *", "Title *")).text_sm().muted();
    track_form_input!(state, ui.text_input(&mut state.edit_draft.title).w_fill().small());
    ui.text(t(state.language, "作者（分号或换行分隔，姓名可含逗号）", "Authors (separate by semicolon or line break, commas allowed in names)")).text_sm().muted();
    track_form_input!(state, ui.text_input(&mut state.edit_draft.authors).w_fill().small());
    ui.row().w_fill().gap(6).children(|ui| {
        ui.column().w(84).gap(2).children(|ui| {
            ui.text(t(state.language, "年份", "Year")).text_sm().muted();
            track_form_input!(state, ui.text_input(&mut state.edit_draft.year).w_fill().small());
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(t(state.language, "期刊 / 会议", "Journal / conference")).text_sm().muted();
            track_form_input!(state, ui.text_input(&mut state.edit_draft.venue).w_fill().small());
        });
    });
    ui.text("DOI").text_sm().muted();
    track_form_input!(state, ui.text_input(&mut state.edit_draft.doi).w_fill().small());
}

/// 渲染扩展元数据折叠区展开/收起切换按钮。
fn render_more_metadata_toggle(ui: &mut Ui<'_>, state: &mut UiViewState) {
    let icon = if state.edit_draft.more_expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    if ui
        .button(t(state.language, "更多元数据（类型/卷期页/出版/摘要/Citekey）", "More metadata"))
        .icon(icon)
        .ghost()
        .small()
        .w_fill()
        .clicked()
    {
        state.edit_draft.more_expanded = !state.edit_draft.more_expanded;
    }
}

/// 渲染 12 类条目类型、卷期页、语种、出版商、ISSN/ISBN、URL、Citekey 与摘要。
fn render_extended_metadata_fields(ui: &mut Ui<'_>, state: &mut UiViewState) {
    if render_entry_type_select(ui, state.language, &mut state.edit_draft.entry_type) {
        state.paper_edit_input_at = Some(std::time::Instant::now());
    }
    render_vol_issue_pages_row(ui, state);
    render_lang_and_publisher_row(ui, state);
    render_issn_and_isbn_row(ui, state);
    ui.text(t(state.language, "原文链接 URL", "Source URL")).text_sm().muted();
    track_form_input!(state, ui.text_input(&mut state.edit_draft.url).placeholder("https://...").w_fill().small());
    ui.text(t(state.language, "Citekey（修改即钉住，留空自动生成）", "Citekey (edit to pin, leave blank to generate)")).text_sm().muted();
    track_form_input!(state, ui.text_input(&mut state.edit_draft.citekey).placeholder(t(state.language, "如 smith2025", "e.g. smith2025")).w_fill().small());
    ui.text(t(state.language, "摘要", "Abstract")).text_sm().muted();
    track_form_input!(state, ui.textarea(&mut state.edit_draft.abstract_text).w_fill().multiline(4));
}

/// 渲染 12 种 BibTeX 规范条目类型下拉选择框。
fn render_entry_type_select(ui: &mut Ui<'_>, lang: crate::UiLanguage, entry_type: &mut String) -> bool {
    let options = [
        ("article".to_owned(), t(lang, "期刊论文 (article)", "Journal article")),
        ("inproceedings".to_owned(), t(lang, "会议论文 (inproceedings)", "Conference paper")),
        ("book".to_owned(), t(lang, "图书 (book)", "Book")),
        ("incollection".to_owned(), t(lang, "文集章节 (incollection)", "Book chapter")),
        ("phdthesis".to_owned(), t(lang, "博士学位论文 (phdthesis)", "PhD thesis")),
        ("mastersthesis".to_owned(), t(lang, "硕士学位论文 (mastersthesis)", "Master’s thesis")),
        ("report".to_owned(), t(lang, "技术报告 (report)", "Technical report")),
        ("newspaper".to_owned(), t(lang, "报纸文章 (newspaper)", "Newspaper article")),
        ("webpage".to_owned(), t(lang, "网页 (webpage)", "Web page")),
        ("preprint".to_owned(), t(lang, "预印本 (preprint)", "Preprint")),
        ("patent".to_owned(), t(lang, "专利 (patent)", "Patent")),
        ("misc".to_owned(), t(lang, "其他 (misc)", "Other")),
    ];
    ui.text(t(lang, "条目类型", "Entry type")).text_sm().muted();
    ui.select(entry_type, &options).w_fill().small().response().changed()
}

/// 渲染卷号、期号与页码三列紧凑输入行。
fn render_vol_issue_pages_row(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().gap(6).children(|ui| {
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(t(state.language, "卷 (Volume)", "Volume")).text_sm().muted();
            track_form_input!(state, ui.text_input(&mut state.edit_draft.volume).w_fill().small());
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(t(state.language, "期 (Issue)", "Issue")).text_sm().muted();
            track_form_input!(state, ui.text_input(&mut state.edit_draft.issue).w_fill().small());
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(t(state.language, "页码 (Pages)", "Pages")).text_sm().muted();
            track_form_input!(state, ui.text_input(&mut state.edit_draft.pages).w_fill().small());
        });
    });
}

/// 渲染语种与出版商两列输入行。
fn render_lang_and_publisher_row(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().gap(6).children(|ui| {
        ui.column().w(96).gap(2).children(|ui| {
            ui.text(t(state.language, "语种", "Language")).text_sm().muted();
            track_form_input!(state, ui.text_input(&mut state.edit_draft.language).placeholder("en / zh").w_fill().small());
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(t(state.language, "出版商", "Publisher")).text_sm().muted();
            track_form_input!(state, ui.text_input(&mut state.edit_draft.publisher).w_fill().small());
        });
    });
}

/// 渲染 ISSN 与 ISBN 两列输入行。
fn render_issn_and_isbn_row(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().gap(6).children(|ui| {
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("ISSN").text_sm().muted();
            track_form_input!(state, ui.text_input(&mut state.edit_draft.issn).w_fill().small());
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("ISBN").text_sm().muted();
            track_form_input!(state, ui.text_input(&mut state.edit_draft.isbn).w_fill().small());
        });
    });
}
