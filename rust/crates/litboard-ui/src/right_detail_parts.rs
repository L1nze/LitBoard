//! 右侧文献详情面板辅助块：行内编辑表单与附件快捷列表。

use crate::integration_state::IntegrationAction;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染文献详情行内编辑表单（标题/作者/年份/期刊/DOI/标签/笔记）。
pub(crate) fn render_inline_edit_form(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    ui.text("标题").text_sm().muted();
    ui.text_input(&mut state.edit_draft.title).w_fill().small();
    ui.text("作者").text_sm().muted();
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
    ui.text("标签（逗号分隔）").text_sm().muted();
    ui.text_input(&mut state.edit_draft.tags).w_fill().small();
    ui.text("阅读笔记（Markdown）").text_sm().muted();
    ui.textarea(&mut state.edit_draft.notes).w_fill().multiline(5);
    if ui.button("保存全部修改").icon(IconName::Save).primary().small().w_fill().clicked() {
        actions.push(UiAction::SavePaperEdits(state.edit_draft.clone()));
        state.detail_editing = false;
    }
}

/// 渲染附件列表与开放获取 PDF 一键下载按钮（点击附件打开内置阅读标签页）。
pub(crate) fn render_attachments_block(
    ui: &mut Ui<'_>,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.text("附件与阅读").text_sm().font_semibold().muted();
        ui.spacer();
        if ui
            .button("获取 PDF")
            .icon(IconName::Download)
            .ghost()
            .small()
            .tooltip("通过 OpenAlex / Semantic Scholar 获取开放获取 PDF 并挂载")
            .clicked()
        {
            actions.push(UiAction::Integration(IntegrationAction::FetchPaperOaPdf(paper.id.clone())));
        }
    });
    if paper.attachments.is_empty() {
        if ui.button("打开文本阅读预览").icon(IconName::FileOpen).outline().small().w_fill().clicked() {
            actions.push(UiAction::OpenPaperReader(paper.id.clone()));
        }
        return;
    }
    for att in &paper.attachments {
        let label = format!("{} · {}", att.kind.to_uppercase(), att.file_name);
        ui.row()
            .w_fill()
            .px(8)
            .py(4)
            .rounded(7)
            .bg(palette.surface_2)
            .hover(|s| s.bg(palette.accent_soft))
            .items_center()
            .children(|ui| {
                ui.icon(IconName::Paperclip).size(12).text_color(palette.accent_text);
                if ui.button(&label).ghost().small().clicked() {
                    actions.push(UiAction::OpenPaperReader(paper.id.clone()));
                }
            });
    }
}
