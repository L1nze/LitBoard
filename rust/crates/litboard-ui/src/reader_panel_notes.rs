//! 阅读器右侧工作台批注全生命周期（点击跳页、删除、行内评论、标签芯片、多选入笔记）与内嵌笔记面板。

use crate::markdown::render_markdown;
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

/// 兼容旧签名的批注列表卡片（支持点击跳页、删除单条批注、整篇生成笔记与导出 Word）。
pub(crate) fn render_basic_annotations_card(
    ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    render_annot_header(ui, tab, 0, None, actions);
    if tab.annotations.is_empty() {
        ui.text("暂无批注，可在左侧 PDF 划词后点击「新建批注」。").text_sm().muted();
        return;
    }
    for ann in &tab.annotations {
        render_basic_annot_card(ui, tab, ann, palette, border, actions);
    }
}

/// 渲染兼容模式下的单条批注卡片（点击跳页、`×` 删除与加入笔记）。
fn render_basic_annot_card(
    ui: &mut Ui<'_>, tab: &ReaderTabView, ann: &PaperAnnotationView,
    palette: &UiPalette, border: Color, actions: &mut Vec<UiAction>,
) {
    let page = resolve_ann_page(None, ann);
    ui.column().w_fill().p(8).gap(4).rounded(7).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(5).items_center().children(|ui| {
            ui.column().size(8, 8).rounded(999).bg(Color::hex(ann.color_hex));
            if ui.button(format!("{} · {}", ann.page_label, ann.kind)).ghost().small().clicked() && let Some(p) = page {
                actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: p }));
            }
            ui.spacer();
            if ui.button("加入笔记").ghost().small().clicked() {
                actions.push(UiAction::Reader(ReaderAction::ExcerptToNote {
                    paper_id: tab.paper_id.clone(), text: ann.text.clone(), comment: ann.comment.clone(), create_new_note: false,
                }));
            }
            if ui.button("×").danger().ghost().small().tooltip("删除批注").clicked() {
                actions.push(UiAction::DeletePaperAnnotation { paper_id: tab.paper_id.clone(), annotation_id: ann.id.clone() });
            }
        });
        ui.text(&ann.text).text_sm();
        if !ann.comment.is_empty() { ui.text(&ann.comment).text_sm().muted(); }
    });
}

/// 渲染完整生命周期批注列表（点击跳页、多选批量入笔记、删除、行内评论编辑与标签芯片）。
pub(crate) fn render_workbench_annotations_full(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let selected_ids: Vec<String> = tab.annotations.iter()
        .filter(|a| state.reader_workbench.selected_annotation_ids.contains(&a.id))
        .map(|a| a.id.clone()).collect();
    let target_note = state.reader_workbench.active_note_id.clone();
    render_annot_header(ui, tab, selected_ids.len(), Some((&selected_ids, target_note.clone())), actions);
    if tab.annotations.is_empty() {
        ui.text("暂无批注，可在左侧 PDF 划词后点击「新建批注」。").text_sm().muted();
        return;
    }
    for ann in &tab.annotations {
        render_full_annot_card(ui, state, tab, ann, palette, border, actions);
    }
}

/// 渲染批注区顶部工具行（批注计数、选中加入笔记、整篇生成笔记与导出 Word）。
fn render_annot_header(
    ui: &mut Ui<'_>, tab: &ReaderTabView, sel_count: usize,
    batch_ctx: Option<(&[String], Option<String>)>, actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text(format_args!("本篇批注 ({})", tab.annotations.len())).text_sm().font_semibold().muted();
        ui.spacer();
        if let Some((ids, target_note_id)) = batch_ctx
            && ui.button(format!("选中加入笔记 ({sel_count})")).primary().small().disabled(ids.is_empty()).clicked()
        {
            actions.push(UiAction::BatchAnnotationsToNote {
                paper_id: tab.paper_id.clone(), annotation_ids: ids.to_vec(), target_note_id,
            });
        }
        if ui.button("整篇生成").outline().small().disabled(tab.annotations.is_empty()).tooltip("汇总全部批注生成笔记").clicked() {
            actions.push(UiAction::Reader(ReaderAction::AllAnnotationsToNote { tab_id: tab.id.clone() }));
        }
        if ui.button("导出 Word").ghost().small().tooltip("导出本篇笔记与批注为 .docx").clicked() {
            actions.push(UiAction::Reader(ReaderAction::RequestExportNoteDocx { tab_id: tab.id.clone() }));
        }
    });
}

/// 渲染完整交互的单条批注卡片（勾选框、跳页、删除、行内评论编辑与标签增删）。
fn render_full_annot_card(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView,
    ann: &PaperAnnotationView, palette: &UiPalette, border: Color, actions: &mut Vec<UiAction>,
) {
    let page = resolve_ann_page(Some(state), ann);
    let mut checked = state.reader_workbench.selected_annotation_ids.contains(&ann.id);
    ui.column().w_fill().p(8).gap(5).rounded(7).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            if ui.checkbox(&mut checked, "").changed() {
                if checked { state.reader_workbench.selected_annotation_ids.insert(ann.id.clone()); }
                else { state.reader_workbench.selected_annotation_ids.remove(&ann.id); }
            }
            ui.column().size(8, 8).rounded(999).bg(Color::hex(ann.color_hex));
            if ui.button(format!("{} · {}", ann.page_label, ann.kind)).ghost().small().tooltip("点击跳页").clicked() && let Some(p) = page {
                actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: p }));
            }
            ui.spacer();
            if ui.button("×").danger().ghost().small().tooltip("删除批注（支持撤销）").clicked() {
                state.reader_workbench.selected_annotation_ids.remove(&ann.id);
                actions.push(UiAction::DeletePaperAnnotation { paper_id: tab.paper_id.clone(), annotation_id: ann.id.clone() });
            }
        });
        let (_, body) = ui.row().w_fill().children_with_response(|ui| { ui.text(&ann.text).text_sm(); });
        if body.clicked() && let Some(p) = page { actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: p })); }
        render_annot_comment_editor(ui, state, tab, ann, actions);
        render_annot_tags_row(ui, state, tab, ann, palette, actions);
    });
}

/// 渲染批注行内评论查看与原地编辑保存控件。
fn render_annot_comment_editor(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView,
    ann: &PaperAnnotationView, actions: &mut Vec<UiAction>,
) {
    let is_editing = state.reader_workbench.editing_comment_id.as_deref() == Some(ann.id.as_str());
    if !is_editing {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            if !ann.comment.is_empty() { ui.text(&ann.comment).text_sm().muted(); }
            ui.spacer();
            let lbl = if ann.comment.is_empty() { "添加评论" } else { "编辑评论" };
            if ui.button(lbl).ghost().small().clicked() {
                state.reader_workbench.editing_comment_id = Some(ann.id.clone());
                state.reader_workbench.editing_comment_draft = ann.comment.clone();
            }
        });
        return;
    }
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let resp = ui.text_input(&mut state.reader_workbench.editing_comment_draft).placeholder("输入批注评论…").w_fill().small().response();
        if resp.submitted() || ui.button("保存").primary().small().clicked() {
            actions.push(UiAction::UpdateAnnotationComment {
                paper_id: tab.paper_id.clone(), annotation_id: ann.id.clone(),
                comment: state.reader_workbench.editing_comment_draft.clone(),
            });
            state.reader_workbench.editing_comment_id = None;
        }
        if ui.button("取消").ghost().small().clicked() { state.reader_workbench.editing_comment_id = None; }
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
            let inp = ui.text_input(&mut state.reader_workbench.tag_input_draft).placeholder("新标签，回车确认").w(104).small().response();
            if inp.submitted() {
                let t = state.reader_workbench.tag_input_draft.trim().to_owned();
                if !t.is_empty() { actions.push(UiAction::AddAnnotationTag { paper_id: tab.paper_id.clone(), annotation_id: ann.id.clone(), tag: t }); }
                (state.reader_workbench.tag_input_draft, state.reader_workbench.tag_input_id) = (String::new(), None);
            }
        } else if ui.button("+ 标签").ghost().small().clicked() {
            (state.reader_workbench.tag_input_id, state.reader_workbench.tag_input_draft) = (Some(ann.id.clone()), String::new());
        }
    });
}

/// 渲染阅读器右侧内嵌笔记面板（多笔记下拉切换、`+ 新建`、编辑/预览分段与保存）。
pub(crate) fn render_embedded_note_panel(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let notes: Vec<_> = state.selected_paper_notes.iter()
        .filter(|n| n.paper_id == tab.paper_id.as_str()).cloned().collect();
    sync_active_note_draft(state, &notes);
    ui.column().w_fill().p(9).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        render_note_panel_header(ui, state, &notes, palette);
        if state.reader_workbench.note_new_open {
            render_new_note_inline_row(ui, state, tab, actions);
        }
        render_note_selector_and_body(ui, state, &notes, palette, border, actions);
    });
}

/// 确保内嵌笔记面板的选中笔记 ID 与编辑草稿与当前文献笔记列表保持一致。
fn sync_active_note_draft(state: &mut UiViewState, notes: &[crate::state_types::PaperNoteView]) {
    let cur_valid = state.reader_workbench.active_note_id.as_deref()
        .is_some_and(|id| notes.iter().any(|n| n.id == id));
    if !cur_valid {
        if let Some(first) = notes.first() {
            state.reader_workbench.active_note_id = Some(first.id.clone());
            state.reader_workbench.note_draft_content = first.content.clone();
        } else {
            state.reader_workbench.active_note_id = None;
            state.reader_workbench.note_draft_content.clear();
        }
    }
}

/// 渲染内嵌笔记卡片顶栏（标题、`+ 新建` 与 `编辑 / 预览` 分段切换）。
fn render_note_panel_header(
    ui: &mut Ui<'_>, state: &mut UiViewState, notes: &[crate::state_types::PaperNoteView], palette: &UiPalette,
) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.icon(IconName::FileText).size(13).text_color(palette.accent_text);
        ui.text(format_args!("文献笔记 ({})", notes.len())).text_sm().font_semibold();
        ui.spacer();
        if ui.button("+ 新建").ghost().small().clicked() {
            state.reader_workbench.note_new_open = !state.reader_workbench.note_new_open;
        }
        let mut mode = usize::from(state.reader_workbench.note_preview_mode);
        if ui.segmented(&mut mode).small().children(|g| { g.item(0, "编辑"); g.item(1, "预览"); }) {
            state.reader_workbench.note_preview_mode = mode == 1;
        }
    });
}

/// 渲染内嵌笔记面板的新建笔记标题输入行。
fn render_new_note_inline_row(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView, actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let resp = ui.text_input(&mut state.reader_workbench.note_new_title).placeholder("新笔记标题…").w_fill().small().response();
        if resp.submitted() || ui.button("创建").primary().small().clicked() {
            let title = if state.reader_workbench.note_new_title.trim().is_empty() {
                "阅读笔记".to_owned()
            } else { state.reader_workbench.note_new_title.trim().to_owned() };
            actions.push(UiAction::CreateNote {
                paper_id: tab.paper_id.clone(), title: title.clone(), content: format!("# {title}\n\n"),
            });
            state.reader_workbench.note_new_title.clear();
            state.reader_workbench.note_new_open = false;
        }
    });
}

/// 渲染多笔记下拉选择器与编辑/Markdown 预览正文区。
fn render_note_selector_and_body(
    ui: &mut Ui<'_>, state: &mut UiViewState, notes: &[crate::state_types::PaperNoteView],
    palette: &UiPalette, border: Color, actions: &mut Vec<UiAction>,
) {
    if notes.is_empty() { ui.text("当前文献暂无独立笔记，点击「+ 新建」开始记录。").text_sm().muted(); return; }
    let opts: Vec<(String, String)> = notes.iter().map(|n| (n.id.clone(), n.title.clone())).collect();
    let mut active_id = state.reader_workbench.active_note_id.clone().unwrap_or_else(|| notes[0].id.clone());
    let prev_id = active_id.clone();
    ui.select(&mut active_id, &opts).w_fill().small();
    if active_id != prev_id && let Some(chosen) = notes.iter().find(|n| n.id == active_id) {
        (state.reader_workbench.active_note_id, state.reader_workbench.note_draft_content) = (Some(chosen.id.clone()), chosen.content.clone());
    }
    if state.reader_workbench.note_preview_mode {
        ui.column().w_fill().p(8).rounded(7).bg(palette.card_bg).border(1, border).children(|ui| { render_markdown(ui, &state.reader_workbench.note_draft_content, palette); });
    } else {
        ui.textarea(&mut state.reader_workbench.note_draft_content).placeholder("输入 Markdown 笔记内容…").w_fill().multiline(4);
        ui.row().w_fill().justify_end().children(|ui| {
            if ui.button("保存笔记").icon(IconName::Save).primary().small().clicked() {
                actions.push(UiAction::UpdateNoteContent { note_id: active_id.clone(), content: state.reader_workbench.note_draft_content.clone() });
            }
        });
    }
}
