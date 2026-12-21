//! 右侧文献详情可选中/可复制元数据区、原地标签增删与原地 Markdown 阅读笔记编辑器（对齐发布版）。

use crate::markdown::render_markdown;
use crate::reader_types::ReaderAction;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::EditPaperDraft;
use crate::theme::{UiPalette, tag_tint};
use cpui::{IconName, Ui};

/// 渲染可选中/可复制的文献标题与结构化元数据行（作者、年份、期刊、bibkey、DOI）。
pub(crate) fn render_selectable_paper_header(
    ui: &mut Ui<'_>,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(4).items_start().children(|ui| {
        ui.text(&paper.title).text_size(15).font_bold().selectable().w_fill();
        if ui.button("复制标题").icon(IconName::Copy).icon_only().ghost().small().tooltip("复制标题").clicked() {
            actions.push(UiAction::Reader(ReaderAction::CopyText(paper.title.clone())));
        }
    });
    let yr = paper.year.map(|y| y.to_string()).unwrap_or_else(|| "—".into());
    render_meta_row(ui, "作者", if paper.authors.is_empty() { "—" } else { &paper.authors }, None, palette, actions);
    render_meta_row(ui, "年份", &yr, None, palette, actions);
    render_meta_row(ui, "期刊", if paper.venue.is_empty() { "—" } else { &paper.venue }, None, palette, actions);
    if !paper.citekey.is_empty() {
        render_meta_row(ui, "bibkey", &paper.citekey, Some(&paper.citekey), palette, actions);
    }
    if !paper.doi.is_empty() {
        render_meta_row(ui, "DOI", &paper.doi, Some(&paper.doi), palette, actions);
    }
}

/// 渲染单行可选中元数据（带可选等宽一键复制按钮）。
fn render_meta_row(
    ui: &mut Ui<'_>,
    label: &str,
    value: &str,
    copy_text: Option<&str>,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let mono = copy_text.is_some();
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(label).text_sm().font_semibold().muted().w(44);
        if mono {
            ui.text(value).text_sm().mono().text_color(palette.text_secondary).selectable().w_fill();
        } else {
            ui.text(value).text_sm().text_color(palette.text_secondary).selectable().w_fill();
        }
        if let Some(raw) = copy_text
            && ui.button("复制").icon(IconName::Copy).icon_only().ghost().small().tooltip(format!("复制 {label}")).clicked()
        {
            actions.push(UiAction::Reader(ReaderAction::CopyText(raw.to_owned())));
        }
    });
}

/// 渲染支持原地移除（`×`）与回车快速添加的标签区（对齐发布版 `#d-tags`）。
pub(crate) fn render_inline_tags_block(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    actions: &mut Vec<UiAction>,
) {
    let is_dark = state.theme_preset.is_dark();
    ui.text("标签").text_sm().font_semibold().muted();
    if !paper.tags.is_empty() {
        ui.flow().w_fill().gap(4).children(|ui| {
            for tag in &paper.tags {
                let custom = state.tags.iter().find(|t| t.name == *tag).and_then(|t| t.color_hex);
                let (bg, fg) = tag_tint(tag, custom, is_dark);
                ui.row().pl(7).pr(3).py(1).gap(2).items_center().rounded(999).bg(bg).children(|ui| {
                    ui.text(tag).text_sm().text_color(fg).selectable();
                    if ui.button("×").ghost().small().tooltip(format!("移除标签 #{tag}")).clicked() {
                        let next: Vec<String> = paper.tags.iter().filter(|t| *t != tag).cloned().collect();
                        actions.push(UiAction::SavePaperEdits(draft_with_tags(paper, &next)));
                    }
                });
            }
        });
    }
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let inp = ui.text_input(&mut state.reader_workbench.detail_tag_input).placeholder("输入标签，回车添加…").w_fill().small().response();
        state.reader_workbench.inline_text_focused |= inp.focused();
        if (inp.submitted() || ui.button("+ 添加").ghost().small().clicked()) && !state.reader_workbench.detail_tag_input.trim().is_empty() {
            let mut next = paper.tags.clone();
            for part in state.reader_workbench.detail_tag_input.split([',', '，', ';', '；']).map(str::trim).filter(|s| !s.is_empty()) {
                if !next.iter().any(|t| t.eq_ignore_ascii_case(part)) { next.push(part.to_owned()); }
            }
            state.reader_workbench.detail_tag_input.clear();
            actions.push(UiAction::SavePaperEdits(draft_with_tags(paper, &next)));
        }
    });
}

/// 渲染可选中/可复制摘要区与原地「编辑 / 预览」Markdown 阅读笔记区（不再跳离详情页）。
pub(crate) fn render_inline_abstract_and_notes(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.row().w_fill().items_center().children(|ui| {
        ui.text("摘要").text_sm().font_semibold().muted();
        ui.spacer();
        if !paper.abstract_text.is_empty()
            && ui.button("复制摘要").icon(IconName::Copy).icon_only().ghost().small().tooltip("复制摘要").clicked()
        {
            actions.push(UiAction::Reader(ReaderAction::CopyText(paper.abstract_text.clone())));
        }
    });
    let abs = if paper.abstract_text.is_empty() { "暂无摘要（可点击顶栏「编辑」录入）" } else { &paper.abstract_text };
    ui.text(abs).text_sm().selectable();
    render_inline_notes_card(ui, state, paper, palette, border, actions);
}

/// 渲染原地可编辑/可预览的阅读笔记卡片（切换文献自动同步草稿，保存直落 SQLite）。
fn render_inline_notes_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    border: cpui::Color,
    actions: &mut Vec<UiAction>,
) {
    if state.reader_workbench.detail_notes_paper_id.as_ref() != Some(&paper.id) {
        state.reader_workbench.detail_notes_paper_id = Some(paper.id.clone());
        state.reader_workbench.detail_notes_draft = paper.notes.clone();
    }
    ui.row().w_fill().items_center().children(|ui| {
        ui.text("阅读笔记").text_sm().font_semibold().muted();
        ui.spacer();
        let mut mode = usize::from(state.notes_preview_mode);
        if ui.segmented(&mut mode).small().children(|g| { g.item(0, "编辑"); g.item(1, "预览"); }) {
            state.notes_preview_mode = mode == 1;
        }
    });
    if !state.notes_preview_mode {
        let ta = ui.textarea(&mut state.reader_workbench.detail_notes_draft).placeholder("使用 Markdown 直接记录研究问题与核心发现…").w_fill().multiline(5).response();
        state.reader_workbench.inline_text_focused |= ta.focused();
        ui.row().w_fill().justify_end().children(|ui| {
            let dirty = state.reader_workbench.detail_notes_draft != paper.notes;
            if ui.button(if dirty { "保存笔记" } else { "已保存" }).icon(IconName::Save).primary().small().disabled(!dirty).clicked() {
                let mut draft = draft_from_paper(paper);
                draft.notes = state.reader_workbench.detail_notes_draft.clone();
                actions.push(UiAction::SavePaperEdits(draft));
            }
        });
        return;
    }
    ui.column().w_fill().p(10).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        let content = &state.reader_workbench.detail_notes_draft;
        if content.trim().is_empty() {
            ui.text("切换至「编辑」直接编写 Markdown 阅读笔记…").text_sm().muted();
        } else {
            render_markdown(ui, content, palette);
        }
    });
}

/// 由只读 `PaperRowView` 构造不丢失任何字段的完整 `EditPaperDraft`。
fn draft_from_paper(p: &PaperRowView) -> EditPaperDraft {
    EditPaperDraft {
        paper_id: Some(p.id.clone()), title: p.title.clone(), authors: p.authors.clone(),
        year: p.year.map(|y| y.to_string()).unwrap_or_default(),
        entry_type: if p.entry_type.is_empty() { "article".into() } else { p.entry_type.clone() },
        venue: p.venue.clone(), volume: p.volume.clone(), issue: p.issue.clone(), pages: p.pages.clone(),
        language: p.language.clone(), publisher: p.publisher.clone(), issn: p.issn.clone(), isbn: p.isbn.clone(),
        doi: p.doi.clone(), url: p.url.clone(), citekey: p.citekey.clone(), abstract_text: p.abstract_text.clone(),
        tags: p.tags.join(", "), notes: p.notes.clone(), more_expanded: false,
    }
}

/// 构造仅替换标签列表的完整 `EditPaperDraft`。
fn draft_with_tags(p: &PaperRowView, tags: &[String]) -> EditPaperDraft {
    let mut draft = draft_from_paper(p);
    draft.tags = tags.join(", ");
    draft
}
