//! 右侧面板 2（委托 `ai_panel`）与面板 3（PDF 批注与独立笔记）。

pub(crate) use crate::ai_panel::render_ai_panel;

use crate::markdown::render_markdown;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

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
