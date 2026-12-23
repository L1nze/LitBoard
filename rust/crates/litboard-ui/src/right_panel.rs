//! 右侧常驻多面板侧栏（可拖拽调宽）、最右 42px 竖向图标轨与面板 1（文献详情+Markdown 预览）。

use crate::research_view::t;
use crate::governance_bars::render_related_papers_block;
use crate::right_detail_meta::{
    render_inline_abstract_and_notes, render_inline_tags_block, render_selectable_paper_header,
};
use crate::right_detail_parts::{render_attachments_block, render_inline_edit_form};
use crate::right_panels_extra::{render_ai_panel, render_annotations_notes_panel};
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::RightPanelTab;
use crate::theme::{UiPalette, rank_chip_colors};
use cpui::{Color, IconName, Ui};

/// 渲染右侧常驻多面板主体（填充 `ui.resizable` 第二栏）。
pub(crate) fn render_right_panel_body(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column()
        .fill()
        .rounded(12)
        .bg(palette.glass_panel)
        .border(1, palette.glass_rim)
        .overflow_hidden()
        .children(|ui| match state.right_panel {
            RightPanelTab::Detail => render_detail_panel(ui, state, palette, actions),
            RightPanelTab::AiAssistant => render_ai_panel(ui, state, palette, actions),
            RightPanelTab::AnnotationsNotes => {
                render_annotations_notes_panel(ui, state, palette, actions);
            }
        });
}

/// 渲染右侧工具栏。
pub(crate) fn render_right_icon_rail(ui: &mut Ui<'_>,state: &UiViewState,palette: &UiPalette,actions: &mut Vec<UiAction>,) {
    let border = ui.theme().border;
    ui.column().w(42).h_fill().py(4).gap(4).items_center().children(|ui| {
        render_right_drawer_toggle(ui, state, palette, actions);
        ui.row().w(20).h(1).my(2).bg(border);
        let notes_tip = if state.active_tab_id.is_some() {
            "阅读工作台（批注 / 摘录 / 划词翻译）"
        } else {
            t(state.language, "批注与笔记", "Notes")
        };
        let tabs = [
            (RightPanelTab::Detail, IconName::Info, t(state.language, "文献详情", "Details")),
            (RightPanelTab::AiAssistant, IconName::Sparkle, t(state.language, "AI 助手", "AI assistant")),
            (RightPanelTab::AnnotationsNotes, IconName::PenTool, notes_tip),
        ];
        for (tab, icon, label) in tabs {
            let active = !state.right_sidebar_collapsed && state.right_panel == tab;
            let bg = if active { palette.glass_panel } else { Color::hex(0).alpha(0.0) };
            let rim = if active { palette.glass_rim } else { Color::hex(0).alpha(0.0) };
            let clicked = ui
                .row().size(30, 30).center().rounded(8).bg(bg).border(1, rim)
                .hover(|s| s.bg(palette.glass_sidebar)).active(|s| s.opacity(0.84))
                .children(|ui| ui.button(label).icon(icon).icon_only().ghost().small().tooltip(label).clicked());
            if clicked {
                actions.push(UiAction::SetRightPanel(tab));
            }
        }
    });
}

/// 渲染最右图标轨顶部的右抽屉样式收起/展开按钮（与左侧轨顶部收起按钮对称呼应）。
fn render_right_drawer_toggle(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let (icon, tip) = if state.right_sidebar_collapsed {
        (IconName::PanelRightCollapsed, "展开右侧栏")
    } else {
        (IconName::PanelRight, "收起右侧栏")
    };
    let clicked = ui
        .row().size(30, 30).center().rounded(7)
        .hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.84))
        .children(|ui| ui.button(tip).icon(icon).icon_only().ghost().small().tooltip(tip).clicked());
    if clicked {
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
    let Some(paper) = state.selected_paper().cloned() else {
        ui.column().fill().center().p(20).gap(6).children(|ui| {
            ui.icon(IconName::Info).size(24).text_color(palette.accent_text);
            ui.text(t(state.language, "选择一篇文献", "Select a paper")).font_semibold();
            ui.text(t(state.language, "详细信息、附件、文件夹归属与阅读笔记将显示在这里。", "Details, files, folders and notes will appear here.")).text_sm().muted();
        });
        return;
    };
    render_detail_header(ui, state, &paper, palette, actions);
    ui.scroll().fill().p(12).gap(10).children(|ui| {
        if state.detail_editing {
            render_inline_edit_form(ui, state, actions);
        } else {
            render_detail_readonly(ui, state, &paper, palette, actions);
        }
    });
}

/// 渲染文献详情标题。
fn render_detail_header(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    _palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row()
        .w_fill()
        .px(10)
        .py(8)
        .gap(4)
        .items_center()
        .children(|ui| {
            let next_status = if paper.status == "reading" { "unread" } else { "reading" };
            let status_lbl = if paper.status == "reading" { t(state.language, "◐ 在读", "◐ Reading") } else { t(state.language, "○ 未读", "○ Unread") };
            if ui.button(status_lbl).outline().small().tooltip("点击切换阅读状态").clicked() {
                actions.push(UiAction::SetPaperStatus(paper.id.clone(), next_status.into()));
            }
            ui.spacer();
            detail_actions(ui, state, paper, actions);
        });
}

/// 渲染文献详情视图（可选中/复制元数据、星级评分、附件、原地标签、文件夹、摘要与原地 Markdown 笔记）。
fn render_detail_readonly(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_selectable_paper_header(ui, paper, palette, actions);
    render_rank_and_rating_row(ui, paper, state.theme_preset.is_dark(), actions);
    render_attachments_block(ui, paper, palette, actions);
    render_inline_tags_block(ui, state, paper, actions);
    render_folders_assign_block(ui, state, paper, palette, actions);
    render_related_papers_block(ui, state, paper, palette, actions);
    render_inline_abstract_and_notes(ui, state, paper, palette, actions);
}

/// 渲染分区语义徽标与可点击 5 星评分条。
fn render_rank_and_rating_row(
    ui: &mut Ui<'_>,
    paper: &PaperRowView,
    is_dark: bool,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        let tokens: Vec<&str> = paper.journal_rank.split(" | ").map(str::trim).filter(|s| !s.is_empty()).collect();
        if !tokens.is_empty() {
            ui.flow().gap(4).children(|ui| {
                for chip in tokens {
                    let (bg, border, fg) = rank_chip_colors(chip, is_dark);
                    ui.row().px(6).py(2).rounded(6).bg(bg).border(1, border).children(|ui| {
                        ui.text(chip).text_size(11).text_color(fg).font_semibold();
                    });
                }
            });
        }
        ui.spacer();
        ui.row().gap(0).items_center().children(|ui| {
            for star in 1..=5u8 {
                let glyph = if star <= paper.rating { "★" } else { "☆" };
                if ui.button(glyph).ghost().small().tooltip(format!("设为 {star} 星")).clicked() {
                    let next = if paper.rating == star { 0 } else { star };
                    actions.push(UiAction::SetPaperRating(paper.id.clone(), next));
                }
            }
        });
    });
}

/// 渲染文献所在文件夹归属开关胶囊。
fn render_folders_assign_block(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if state.folders.is_empty() { return; }
    let border = ui.theme().border;
    ui.text(t(state.language, "所在文件夹", "Folders")).text_sm().font_semibold().muted();
    ui.flow().w_fill().gap(5).children(|ui| {
        for folder in &state.folders {
            let inside = paper.folder_ids.contains(&folder.id);
            let (bg, bd, fg, label) = if inside {
                (palette.accent_soft, palette.accent_text.alpha(0.32), palette.accent_text, format!("{}  ×", folder.name))
            } else {
                (palette.surface_2, border, palette.text_secondary, format!("+ {}", folder.name))
            };
            let (_, resp) = ui
                .row().px(8).py(3).rounded(999).bg(bg).border(1, bd)
                .hover(|s| s.bg(palette.accent_soft))
                .active(|s| s.opacity(0.82))
                .children_with_response(|ui| { ui.text(label).text_size(11.5).text_color(fg); });
            if resp.hovered() { ui.set_cursor(cpui::CursorIcon::Pointer); }
            if resp.clicked() { actions.push(UiAction::TogglePaperFolder(paper.id.clone(), folder.id.clone())); }
        }
    });
}

/// 渲染详情操作。
fn detail_actions(ui: &mut Ui<'_>, state: &mut UiViewState, paper: &PaperRowView, actions: &mut Vec<UiAction>) {
    if state.detail_editing {
        if ui.button(t(state.language, "保存", "Save")).icon(IconName::Save).primary().small().clicked() {
            actions.push(UiAction::SavePaperEdits(state.edit_draft.clone()));
            state.detail_editing = false;
        }
        if ui.button(t(state.language, "取消", "Cancel")).ghost().small().clicked() {
            state.detail_editing = false;
        }
    } else {
        if ui.button(t(state.language, "编辑", "Edit")).icon(IconName::Edit).ghost().small().clicked() {
            state.begin_inline_edit();
        }
        if ui.button(t(state.language, "引用", "Cite")).icon(IconName::Quote).ghost().small().clicked() {
            state.cite_dialog_open = true;
        }
        if ui.button(t(state.language, "阅读", "Read")).icon(IconName::FileOpen).icon_only().ghost().small().tooltip("打开阅读标签").clicked() {
            actions.push(UiAction::OpenPaperReader(paper.id.clone()));
        }
        if paper.deleted {
            if ui.button(t(state.language, "恢复", "Restore")).icon(IconName::Undo).icon_only().ghost().small().tooltip("恢复文献").clicked() {
                actions.push(UiAction::RestorePaper(paper.id.clone()));
            }
        } else if ui.button(t(state.language, "删除", "Delete")).icon(IconName::Trash).icon_only().ghost().small().tooltip("移入回收站").clicked() {
            ui.open_dialog("confirm-delete");
        }
    }
}
