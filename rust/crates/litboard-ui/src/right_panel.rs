//! 渲染右侧工具轨、文献详情和助手面板。

use crate::research_view::t;
use crate::governance_bars::render_related_papers_block;
use crate::right_detail_meta::{
    render_abstract, render_inline_notes, render_inline_tags_block, render_paper_metadata, render_paper_title, render_publication,
};
use crate::right_detail_parts::{render_attachments_block, render_inline_edit_form};
#[path = "right_detail_folders.rs"]
mod detail_folders;
#[path = "right_detail_links.rs"]
mod detail_links;
#[path = "right_detail_layout.rs"]
mod detail_layout;
pub use detail_layout::DETAIL_SECTION_KEYS;
pub(crate) use detail_layout::DetailSection;
use crate::right_panels_extra::{render_ai_panel, render_annotations_notes_panel};
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::RightPanelTab;
use crate::theme::{UiPalette, rail_button, rank_chip_colors};
use crate::workspace_layout::RAIL_WIDTH;
use cpui::{Color, IconName, Ui};

/// 打开独立笔记或在新窗口打开。
pub(crate) fn note_open_actions(ui: &mut Ui<'_>, palette: &UiPalette, paper: Option<&litboard_types::PaperId>, note: &str, actions: &mut Vec<UiAction>) {
    let open = palette.t("打开笔记", "Open note");
    if ui.button(open).icon(IconName::FileOpen).icon_only().ghost().small().tooltip(open).clicked() {
        actions.push(UiAction::Workspace(crate::WorkspaceAction::OpenNote { paper_id: paper.cloned(), note_id: note.to_owned() }));
    }
    let window = palette.t("在新窗口打开笔记", "Open note in new window");
    if ui.button(window).icon(IconName::WindowRestore).icon_only().ghost().small().tooltip(window).clicked() {
        actions.push(UiAction::Workspace(crate::WorkspaceAction::OpenNoteInNewWindow { paper_id: paper.cloned(), note_id: note.to_owned() }));
    }
}

/// 给可调宽的右栏提供独立阅读面。
pub(crate) fn render_right_panel_body(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let empty = state.right_panel == RightPanelTab::Detail && state.focused_paper().is_none();
    let bg = if empty { palette.glass_sidebar } else { palette.card_bg };
    let border = if empty { ui.theme().border } else { palette.glass_rim };
    ui.column()
        .fill()
        .rounded(8)
        .bg(bg)
        .border(1, border)
        .overflow_hidden()
        .children(|ui| match state.right_panel {
            RightPanelTab::Detail => render_detail_panel(ui, state, palette, actions),
            RightPanelTab::AiAssistant => render_ai_panel(ui, state, palette, actions),
            RightPanelTab::AnnotationsNotes => {
                if !crate::reader::render_focused_panel(ui, state, palette, actions) {
                    render_annotations_notes_panel(ui, state, palette, actions);
                }
            }
        });
}

/// 渲染右侧面板入口和收起按钮。
pub(crate) fn render_right_icon_rail(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    ui.column().w(RAIL_WIDTH).h_fill().py(4).gap(4).items_center().children(|ui| {
        render_right_drawer_toggle(ui, state, palette, actions);
        ui.row().w(20).h(1).my(2).bg(border);
        let notes = if state.active_tab_id.is_some() {
            palette.t("阅读工作台（批注 / 摘录 / 划词翻译）", "Reading workbench")
        } else { palette.t("批注与笔记", "Notes") };
        for (id, tab, icon, label) in [
            ("right-detail", RightPanelTab::Detail, IconName::Info, palette.t("文献详情", "Details")),
            ("right-assistant", RightPanelTab::AiAssistant, IconName::Sparkle, palette.t("AI 助手", "AI assistant")),
            ("right-notes", RightPanelTab::AnnotationsNotes, IconName::PenTool, notes),
        ] {
            let active = !state.right_sidebar_collapsed && state.right_panel == tab;
            if rail_button(ui, id, label, icon, label, active, palette).clicked() {
                actions.push(UiAction::SetRightPanel(tab));
            }
        }
    });
}

/// 渲染右侧栏收起和展开按钮。
fn render_right_drawer_toggle(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let (icon, tip) = if state.right_sidebar_collapsed {
        (IconName::PanelRightCollapsed, palette.t("展开右侧栏", "Show right sidebar"))
    } else {
        (IconName::PanelRight, palette.t("收起右侧栏", "Hide right sidebar"))
    };
    if rail_button(ui, "right-toggle", tip, icon, tip, !state.right_sidebar_collapsed, palette).clicked() {
        actions.push(UiAction::ToggleRightSidebar);
    }
}

/// 渲染文献详情。
pub(crate) fn render_detail_panel(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    state.reader_workbench.inline_text_focused = false;
    let Some(paper) = state.focused_paper().cloned() else {
        ui.column().fill().center().p(20).gap(7).children(|ui| {
            ui.icon(IconName::FileText).size(18).text_color(palette.text_secondary);
            ui.text(palette.t("选择一篇文献", "Select a paper")).text_sm().text_color(palette.text_secondary);
        });
        return;
    };
    render_detail_header(ui, state, &paper, actions);
    ui.key(("detail-paper", &paper.id, state.detail_editing), |ui| {
        ui.scroll().fill().px(14).py(6).gap(9).children(|ui| {
            if state.detail_editing {
                render_inline_edit_form(ui, state, actions);
            } else {
                render_paper_title(ui, &paper, palette, actions);
                render_detail_readonly(ui, state, &paper, palette, actions);
            }
        });
    });
}

/// 提供阅读状态与详情操作。
fn render_detail_header(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    actions: &mut Vec<UiAction>,
) {
    ui.row()
        .w_fill()
        .px(14)
        .py(6)
        .gap(4)
        .items_center()
        .children(|ui| {
            let next_status = if paper.status == "reading" { "unread" } else { "reading" };
            let status_lbl = if paper.status == "reading" { t(state.language, "◐ 在读", "◐ Reading") } else { t(state.language, "○ 未读", "○ Unread") };
            if ui.button(status_lbl).ghost().small().tooltip(t(state.language, "点击切换阅读状态", "Toggle reading status")).clicked() {
                actions.push(UiAction::SetPaperStatus(paper.id.clone(), next_status.into()));
            }
            ui.spacer();
            detail_actions(ui, state, paper, actions);
        });
}

/// 渲染文献详情字段、附件、归类与笔记。
fn render_detail_readonly(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_publication(ui, paper, palette);
    let section = DetailSection::Info;
    let open = section.is_open(state);
    section.group(ui, |ui| {
        section.heading(ui, palette.t("文献信息", "Information"), open, actions, |_, _| {});
        if open {
            render_paper_metadata(ui, paper, palette, actions);
            detail_links::render_publication_tools(ui, state, paper, palette, actions);
            render_assessment(ui, paper, palette, state.theme_preset.is_dark(), actions);
        }
    });
    render_attachments_block(ui, state, paper, palette, actions);
    render_abstract(ui, paper, palette, DetailSection::Abstract.is_open(state), actions);
    render_inline_tags_block(ui, state, paper, palette, actions);
    detail_folders::render(ui, state, paper, palette, actions);
    render_related_papers_block(ui, state, paper, palette, actions);
    render_inline_notes(ui, state, paper, palette, actions);
}

/// 分开显示期刊分区与个人评分。
fn render_assessment(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette, is_dark: bool, actions: &mut Vec<UiAction>) {
    if !paper.journal_rank.trim().is_empty() {
        let (text_tone, tone_mix) = if is_dark { (Color::hex(0xffffff), 0.12) } else { (Color::hex(0x000000), 0.24) };
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(palette.t("期刊分区", "Journal rank")).text_sm().text_color(palette.text_secondary);
            ui.flow().w_fill().gap(4).children(|ui| {
                for chip in paper.journal_rank.split(" | ").map(str::trim).filter(|s| !s.is_empty()) {
                    let (bg, border, fg) = rank_chip_colors(chip, is_dark);
                    ui.row().px(6).py(2).rounded(4).bg(bg).border(1, border).children(|ui| {
                        ui.text(chip).text_size(11).text_color(fg.mix(text_tone, tone_mix)).font_semibold();
                    });
                }
            });
        });
    }
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(palette.t("评分", "Rating")).text_sm().text_color(palette.text_secondary);
        ui.spacer();
        render_rating(ui, paper, palette, actions);
    });
}

/// 显示五级可点击评分。
fn render_rating(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().items_center().children(|ui| {
        for star in 1..=5u8 {
            let glyph = if star <= paper.rating { "★" } else { "☆" };
            if ui.button(glyph).ghost().small().tooltip(format!("{}{star}{}", palette.t("设为 ", "Rate "), palette.t(" 星", " ★"))).clicked() {
                let next = if paper.rating == star { 0 } else { star };
                actions.push(UiAction::SetPaperRating(paper.id.clone(), next));
            }
        }
    });
}

/// 在窄侧栏优先保留详情操作图标。
fn detail_actions(ui: &mut Ui<'_>, state: &mut UiViewState, paper: &PaperRowView, actions: &mut Vec<UiAction>) {
    if state.detail_editing {
        render_edit_actions(ui, state, actions);
        return;
    }
    let compact = ui.available_width() < 268.0 + f32::from(state.settings.font_scale_pct.saturating_sub(100));
    let edit_label = t(state.language, "编辑", "Edit");
    let cite_label = t(state.language, "引用", "Cite");
    let edit = ui.button(edit_label).icon(IconName::Edit).ghost().small();
    if (if compact { edit.icon_only() } else { edit }).tooltip(edit_label).clicked() {
        state.begin_inline_edit();
    }
    let cite = ui.button(cite_label).icon(IconName::Quote).ghost().small();
    if (if compact { cite.icon_only() } else { cite }).tooltip(cite_label).clicked() {
        state.cite_dialog_open = true;
    }
    if ui.button(t(state.language, "阅读", "Read")).icon(IconName::FileOpen).icon_only().ghost().small().tooltip(t(state.language, "打开阅读标签", "Open in reader")).clicked() {
        actions.push(UiAction::OpenPaperReader(paper.id.clone()));
    }
    if paper.deleted {
        if ui.button(t(state.language, "恢复", "Restore")).icon(IconName::Undo).icon_only().ghost().small().tooltip(t(state.language, "恢复文献", "Restore paper")).clicked() {
            actions.push(UiAction::RestorePaper(paper.id.clone()));
        }
    } else if ui.button(t(state.language, "删除", "Delete")).icon(IconName::Trash).icon_only().ghost().small().tooltip(t(state.language, "移入回收站", "Move to Trash")).clicked() {
        ui.open_dialog("confirm-delete");
    }
}

/// 提供详情编辑的保存和取消操作。
fn render_edit_actions(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if ui.button(t(state.language, "保存", "Save")).icon(IconName::Save).primary().small().clicked() {
        actions.push(UiAction::SavePaperEdits(state.edit_draft.clone()));
    }
    if ui.button(t(state.language, "取消", "Cancel")).ghost().small().clicked() {
        state.cancel_inline_edit();
    }
}
