//! 右侧文献详情完整 16 字段分组编辑表单（基础信息 + 可折叠扩展元数据）。

use crate::state::{UiAction, UiViewState};
use cpui::{IconName, Ui};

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
    ui.text("标签（逗号分隔）").text_sm().muted();
    ui.text_input(&mut state.edit_draft.tags).w_fill().small();
    ui.text("阅读笔记（Markdown）").text_sm().muted();
    ui.textarea(&mut state.edit_draft.notes).w_fill().multiline(5);
    if ui.button("保存全部修改").icon(IconName::Save).primary().small().w_fill().clicked() {
        actions.push(UiAction::SavePaperEdits(state.edit_draft.clone()));
        state.detail_editing = false;
    }
}

/// 渲染标题、作者、年份、期刊/会议与 DOI 基础字段。
fn render_basic_fields(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.text("标题 *").text_sm().muted();
    ui.text_input(&mut state.edit_draft.title).w_fill().small();
    ui.text("作者（逗号或分号分隔）").text_sm().muted();
    ui.text_input(&mut state.edit_draft.authors).w_fill().small();
    ui.row().w_fill().gap(6).children(|ui| {
        ui.column().w(84).gap(2).children(|ui| {
            ui.text("年份").text_sm().muted();
            ui.text_input(&mut state.edit_draft.year).w_fill().small();
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("期刊 / 会议").text_sm().muted();
            ui.text_input(&mut state.edit_draft.venue).w_fill().small();
        });
    });
    ui.text("DOI").text_sm().muted();
    ui.text_input(&mut state.edit_draft.doi).w_fill().small();
}

/// 渲染扩展元数据折叠区展开/收起切换按钮。
fn render_more_metadata_toggle(ui: &mut Ui<'_>, state: &mut UiViewState) {
    let icon = if state.edit_draft.more_expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    if ui
        .button("更多元数据（类型/卷期页/出版/摘要/Citekey）")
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
    render_entry_type_select(ui, &mut state.edit_draft.entry_type);
    render_vol_issue_pages_row(ui, state);
    render_lang_and_publisher_row(ui, state);
    render_issn_and_isbn_row(ui, state);
    ui.text("原文链接 URL").text_sm().muted();
    ui.text_input(&mut state.edit_draft.url).placeholder("https://...").w_fill().small();
    ui.text("Citekey（修改即钉住，留空自动生成）").text_sm().muted();
    ui.text_input(&mut state.edit_draft.citekey).placeholder("如 smith2025").w_fill().small();
    ui.text("摘要").text_sm().muted();
    ui.textarea(&mut state.edit_draft.abstract_text).w_fill().multiline(4);
}

/// 渲染 12 种 BibTeX 规范条目类型下拉选择框。
fn render_entry_type_select(ui: &mut Ui<'_>, entry_type: &mut String) {
    let options = [
        ("article".to_owned(), "期刊论文 (article)"),
        ("inproceedings".to_owned(), "会议论文 (inproceedings)"),
        ("book".to_owned(), "图书 (book)"),
        ("incollection".to_owned(), "文集章节 (incollection)"),
        ("phdthesis".to_owned(), "博士学位论文 (phdthesis)"),
        ("mastersthesis".to_owned(), "硕士学位论文 (mastersthesis)"),
        ("report".to_owned(), "技术报告 (report)"),
        ("newspaper".to_owned(), "报纸文章 (newspaper)"),
        ("webpage".to_owned(), "网页 (webpage)"),
        ("preprint".to_owned(), "预印本 (preprint)"),
        ("patent".to_owned(), "专利 (patent)"),
        ("misc".to_owned(), "其他 (misc)"),
    ];
    ui.text("条目类型").text_sm().muted();
    ui.select(entry_type, &options).w_fill().small();
}

/// 渲染卷号、期号与页码三列紧凑输入行。
fn render_vol_issue_pages_row(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().gap(6).children(|ui| {
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("卷 (Volume)").text_sm().muted();
            ui.text_input(&mut state.edit_draft.volume).w_fill().small();
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("期 (Issue)").text_sm().muted();
            ui.text_input(&mut state.edit_draft.issue).w_fill().small();
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("页码 (Pages)").text_sm().muted();
            ui.text_input(&mut state.edit_draft.pages).w_fill().small();
        });
    });
}

/// 渲染语种与出版商两列输入行。
fn render_lang_and_publisher_row(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().gap(6).children(|ui| {
        ui.column().w(96).gap(2).children(|ui| {
            ui.text("语种").text_sm().muted();
            ui.text_input(&mut state.edit_draft.language).placeholder("en / zh").w_fill().small();
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("出版商").text_sm().muted();
            ui.text_input(&mut state.edit_draft.publisher).w_fill().small();
        });
    });
}

/// 渲染 ISSN 与 ISBN 两列输入行。
fn render_issn_and_isbn_row(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().gap(6).children(|ui| {
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("ISSN").text_sm().muted();
            ui.text_input(&mut state.edit_draft.issn).w_fill().small();
        });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("ISBN").text_sm().muted();
            ui.text_input(&mut state.edit_draft.isbn).w_fill().small();
        });
    });
}
