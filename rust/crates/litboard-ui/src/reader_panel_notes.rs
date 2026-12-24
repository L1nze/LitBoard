//! 阅读器右侧工作台批注全生命周期（点击跳页、删除、行内评论、标签芯片、多选入笔记）与内嵌笔记面板。

use crate::epub_reader::EpubAction;
use crate::reader_types::{ReaderAction, ReaderTabView};
use crate::state::{UiAction, UiViewState};
use crate::state_types::PaperAnnotationView;
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

/// 从页码标签（如 `"第 3 页"` / `"P.3"`）解析 1 基页码。
pub(crate) fn parse_page_1based(label: &str) -> Option<usize> {
    let digits: String = label.chars().filter(char::is_ascii_digit).collect();
    digits.parse::<usize>().ok().filter(|&n| n >= 1)
}

/// 解析批注对应的 1 基页码（优先查状态投影映射，缺失时回退解析 `page_label`）。
fn resolve_ann_page(state: Option<&UiViewState>, ann: &PaperAnnotationView) -> Option<usize> {
    state.and_then(|s| s.annotation_pages.get(&ann.id).copied()).or_else(|| parse_page_1based(&ann.page_label))
}

/// 显示文献批注与操作。
pub(crate) fn render_workbench_annotations_full(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let selected_ids: Vec<String> = tab.annotations.iter()
        .filter(|a| state.reader_workbench.selected_annotation_ids.contains(&a.id))
        .map(|a| a.id.clone()).collect();
    let target_note = state.reader_workbench.active_note_id.clone();
    render_annot_header(ui, palette, tab, selected_ids.len(), Some((&selected_ids, target_note.clone())), actions);
    if tab.annotations.is_empty() {
        let label = if tab.kind == "EPUB" { palette.t("请选择正文段落创建批注。", "Select a paragraph to annotate.") }
            else { palette.t("暂无批注，可在左侧 PDF 划词后点击「新建批注」。", "Select text in the PDF and click Annotate.") };
        ui.text(label).text_sm().muted();
        return;
    }
    for ann in &tab.annotations {
        render_full_annot_card(ui, state, tab, ann, palette, border, actions);
    }
}

/// 显示批注计数与批量操作。
fn render_annot_header(
    ui: &mut Ui<'_>, palette: &UiPalette, tab: &ReaderTabView, sel_count: usize,
    batch_ctx: Option<(&[String], Option<String>)>, actions: &mut Vec<UiAction>,
) {
    ui.text(format_args!("{} ({})", palette.t("本附件批注", "Annotations"), tab.annotations.len())).text_sm().font_semibold().muted();
    ui.row().w_fill().flex_wrap().gap(4).items_center().children(|ui| {
        if let Some((ids, target_note_id)) = batch_ctx
            && ui.button(format!("{} ({sel_count})", palette.t("选中加入笔记", "Add selected"))).primary().small().disabled(ids.is_empty()).clicked()
        {
            actions.push(if tab.kind == "EPUB" { epub_action(tab, EpubAction::AnnotationsToNote(ids.to_vec())) }
                else { UiAction::BatchAnnotationsToNote { paper_id: tab.paper_id.clone(), annotation_ids: ids.to_vec(), target_note_id } });
        }
        if ui.button(palette.t("整篇生成", "New summary")).outline().small().disabled(tab.annotations.is_empty()).tooltip(palette.t("汇总本附件批注生成新笔记", "Create a note from all annotations in this attachment")).clicked() {
            actions.push(if tab.kind == "EPUB" { epub_action(tab, EpubAction::SummarizeAnnotations) }
                else { UiAction::Reader(ReaderAction::AllAnnotationsToNote { tab_id: tab.id.clone() }) });
        }
        if tab.kind != "EPUB" && ui.button(palette.t("批注 Word", "Export marks to Word")).ghost().small().disabled(tab.annotations.is_empty()).clicked() {
            actions.push(UiAction::Reader(ReaderAction::RequestExportAnnotationsDocx { tab_id: tab.id.clone() }));
        }
    });
}

/// 显示批注卡片和选中状态。
fn render_full_annot_card(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView,
    ann: &PaperAnnotationView, palette: &UiPalette, border: Color, actions: &mut Vec<UiAction>,
) {
    let (bg, border) = if tab.kind == "EPUB" {
        (palette.surface_2, border)
    } else if state.reader_workbench.selected_annotation_ids.contains(&ann.id) {
        (palette.accent_soft, palette.accent_text)
    } else {
        (palette.card_bg, palette.glass_rim)
    };
    ui.column().w_fill().p(8).gap(5).rounded(7).bg(bg).border(1, border).children(|ui| {
        render_annotation_card_header(ui, state, tab, ann, palette, actions);
        let (_, body) = ui.row().w_fill().children_with_response(|ui| { ui.text(&ann.text).text_sm().selectable(); });
        if body.clicked() && let Some(action) = focus_annotation(state, tab, ann) { actions.push(action); }
        render_annot_comment_editor(ui, state, tab, ann, palette, actions);
        render_annot_tags_row(ui, state, tab, ann, palette, actions);
    });
}

/// 显示批注选择、定位与删除按钮。
fn render_annotation_card_header(ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView, ann: &PaperAnnotationView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let mut checked = state.reader_workbench.selected_annotation_ids.contains(&ann.id);
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        if ui.checkbox(&mut checked, "").changed() {
            if checked { state.reader_workbench.selected_annotation_ids.insert(ann.id.clone()); }
            else { state.reader_workbench.selected_annotation_ids.remove(&ann.id); }
        }
        ui.column().size(8, 8).rounded(999).bg(Color::hex(ann.color_hex));
        if ui.button(annotation_label(state, ann, palette)).ghost().small()
            .tooltip(palette.t("定位原文", "Go to source")).clicked()
            && let Some(action) = focus_annotation(state, tab, ann) { actions.push(action); }
        ui.spacer();
        if tab.kind == "EPUB" && ui.button(palette.t("加到笔记", "Add to note")).ghost().small().clicked() {
            actions.push(epub_action(tab, EpubAction::AnnotationsToNote(vec![ann.id.clone()])));
        }
        let delete = palette.t("删除批注（支持撤销）", "Delete annotation (can be undone)");
        if ui.button(delete).icon(IconName::Close).icon_only().danger().ghost().small().tooltip(delete).clicked() {
            state.reader_workbench.selected_annotation_ids.remove(&ann.id);
            actions.push(UiAction::DeletePaperAnnotation { paper_id: tab.paper_id.clone(), annotation_id: ann.id.clone() });
        }
    });
}

/// 显示批注类型和投影页码。
fn annotation_label(state: &UiViewState, ann: &PaperAnnotationView, palette: &UiPalette) -> String {
    let kind = match ann.kind.as_str() {
        "highlight" => palette.t("高亮", "Highlight"),
        "underline" => palette.t("下划线", "Underline"),
        "note" => palette.t("笔记", "Note"),
        "ink" => palette.t("手写", "Ink"),
        other => other,
    };
    if palette.language == crate::UiLanguage::EnUs
        && let Some(page) = state.annotation_pages.get(&ann.id) {
        format!("Page {page} · {kind}")
    } else {
        format!("{} · {kind}", ann.page_label)
    }
}

/// 选择当前附件的原文定位方式。
fn focus_annotation(state: &UiViewState, tab: &ReaderTabView, ann: &PaperAnnotationView) -> Option<UiAction> {
    if tab.kind == "EPUB" { return Some(epub_action(tab, EpubAction::FocusAnnotation(ann.id.clone()))); }
    resolve_ann_page(Some(state), ann).map(|p| UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: p }))
}

/// 绑定当前电子书标签。
fn epub_action(tab: &ReaderTabView, action: EpubAction) -> UiAction {
    UiAction::Epub { tab_id: tab.id.clone(), action }
}

/// 渲染批注行内评论查看与原地编辑保存控件。
fn render_annot_comment_editor(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView,
    ann: &PaperAnnotationView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let is_editing = state.reader_workbench.editing_comment_id.as_deref() == Some(ann.id.as_str());
    if !is_editing {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            if !ann.comment.is_empty() { ui.text(&ann.comment).text_sm().muted().selectable(); }
            ui.spacer();
            let lbl = if ann.comment.is_empty() { palette.t("添加评论", "Add comment") } else { palette.t("编辑评论", "Edit comment") };
            if ui.button(lbl).ghost().small().clicked() {
                state.reader_workbench.editing_comment_id = Some(ann.id.clone());
                state.reader_workbench.editing_comment_draft = ann.comment.clone();
            }
        });
        return;
    }
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let resp = ui.text_input(&mut state.reader_workbench.editing_comment_draft).placeholder(palette.t("输入批注评论…", "Annotation comment…")).w_fill().small().response();
        state.reader_workbench.inline_text_focused |= resp.focused() || resp.lost_focus();
        if resp.submitted() || ui.button(palette.t("保存", "Save")).primary().small().clicked() {
            actions.push(UiAction::UpdateAnnotationComment {
                paper_id: tab.paper_id.clone(), annotation_id: ann.id.clone(),
                comment: state.reader_workbench.editing_comment_draft.clone(),
            });
            state.reader_workbench.editing_comment_id = None;
        }
        if ui.button(palette.t("取消", "Cancel")).ghost().small().clicked() { state.reader_workbench.editing_comment_id = None; }
    });
}

/// 渲染批注标签可移除芯片列表与紧凑 `+ 标签` 输入框。
fn render_annot_tags_row(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView,
    ann: &PaperAnnotationView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let tags = state.annotation_tags.get(&ann.id).cloned().unwrap_or_default();
    let adding = state.reader_workbench.tag_input_id.as_deref() == Some(ann.id.as_str());
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        for tag in &tags {
            let (_, chip) = ui.row().px(6).py(1).rounded(999).bg(palette.accent_soft).children_with_response(|ui| {
                ui.text(format_args!("#{tag} ×")).text_size(11).text_color(palette.accent_text);
            });
            if chip.clicked() { actions.push(UiAction::RemoveAnnotationTag { paper_id: tab.paper_id.clone(), annotation_id: ann.id.clone(), tag: tag.clone() }); }
        }
        if adding {
            let inp = ui.text_input(&mut state.reader_workbench.tag_input_draft).placeholder(palette.t("新标签，回车确认", "New tag, press Enter")).w(148).small().response();
            state.reader_workbench.inline_text_focused |= inp.focused() || inp.lost_focus();
            if inp.submitted() {
                let t = state.reader_workbench.tag_input_draft.trim().to_owned();
                if !t.is_empty() { actions.push(UiAction::AddAnnotationTag { paper_id: tab.paper_id.clone(), annotation_id: ann.id.clone(), tag: t }); }
                (state.reader_workbench.tag_input_draft, state.reader_workbench.tag_input_id) = (String::new(), None);
            }
        } else if ui.button(palette.t("+ 标签", "+ Tag")).ghost().small().clicked() {
            (state.reader_workbench.tag_input_id, state.reader_workbench.tag_input_draft) = (Some(ann.id.clone()), String::new());
        }
    });
}

#[path = "reader_note_editor.rs"]
mod editor;
pub(crate) use editor::render_embedded_note_panel;
