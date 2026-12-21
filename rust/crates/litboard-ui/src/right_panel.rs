//! 右侧常驻多面板侧栏（可拖拽调宽）、最右 42px 竖向图标轨与面板 1（文献详情+Markdown 预览）。

use crate::governance_bars::render_related_papers_block;
use crate::markdown::render_markdown;
use crate::right_detail_parts::{render_attachments_block, render_inline_edit_form};
use crate::right_panels_extra::{render_ai_panel, render_annotations_notes_panel};
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::RightPanelTab;
use crate::theme::{UiPalette, rank_chip_colors, tag_tint};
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

/// 渲染最右 42px 竖向图标轨（顶部右抽屉收起/展开开关 + 分割线 + 三项功能面板入口）。
pub(crate) fn render_right_icon_rail(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().w(42).h_fill().py(4).gap(4).items_center().children(|ui| {
        render_right_drawer_toggle(ui, state, palette, actions);
        ui.row().w(20).h(1).my(2).bg(border);
        let notes_tip = if state.active_tab_id.is_some() {
            "阅读工作台（批注 / 摘录 / 划词翻译）"
        } else {
            "批注与笔记"
        };
        let tabs = [
            (RightPanelTab::Detail, IconName::Info, "文献详情"),
            (RightPanelTab::AiAssistant, IconName::Sparkle, "AI 助手"),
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

/// 渲染面板 1：文献详情（查看态与行内编辑态；供文献库与阅读器右侧栏共用）。
pub(crate) fn render_detail_panel(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let Some(paper) = state.selected_paper().cloned() else {
        ui.column().fill().center().p(20).gap(6).children(|ui| {
            ui.icon(IconName::Info).size(24).text_color(palette.accent_text);
            ui.text("选择一篇文献").font_semibold();
            ui.text("详细信息、附件、文件夹归属与阅读笔记将显示在这里。").text_sm().muted();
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

/// 渲染文献详情顶部操作条（严格对齐发布版状态切换、编辑、引用、阅读、删除与清除选择）。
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
            let status_lbl = if paper.status == "reading" { "◐ 在读" } else { "○ 未读" };
            if ui.button(status_lbl).outline().small().tooltip("点击切换阅读状态").clicked() {
                actions.push(UiAction::SetPaperStatus(paper.id.clone(), next_status.into()));
            }
            ui.spacer();
            if state.detail_editing {
                if ui.button("保存").icon(IconName::Save).primary().small().clicked() {
                    actions.push(UiAction::SavePaperEdits(state.edit_draft.clone()));
                    state.detail_editing = false;
                }
                if ui.button("取消").ghost().small().clicked() {
                    state.detail_editing = false;
                }
            } else {
                if ui.button("编辑").icon(IconName::Edit).ghost().small().clicked() {
                    state.begin_inline_edit();
                }
                if ui.button("引用").icon(IconName::Quote).ghost().small().clicked() {
                    state.cite_dialog_open = true;
                }
                if ui.button("阅读").icon(IconName::FileOpen).icon_only().ghost().small().tooltip("打开阅读标签").clicked() {
                    actions.push(UiAction::OpenPaperReader(paper.id.clone()));
                }
                if paper.deleted {
                    if ui.button("恢复").icon(IconName::Undo).icon_only().ghost().small().tooltip("恢复文献").clicked() {
                        actions.push(UiAction::RestorePaper(paper.id.clone()));
                    }
                } else if ui.button("删除").icon(IconName::Trash).icon_only().ghost().small().tooltip("移入回收站").clicked() {
                    ui.open_dialog("confirm-delete");
                }
            }
        });
}

/// 渲染文献详情只读视图（元数据、星级评分、附件、标签、文件夹、摘要与 Markdown 笔记）。
fn render_detail_readonly(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.text(&paper.title).text_size(15).font_bold();
    let yr = paper.year.map(|y| y.to_string()).unwrap_or_else(|| "年份未知".into());
    ui.text(format_args!("{} · {} · {}", paper.authors, yr, paper.venue))
        .text_sm()
        .text_color(palette.text_secondary);
    render_rank_and_rating_row(ui, paper, state.theme_preset.is_dark(), actions);
    if !paper.doi.is_empty() {
        ui.row().w_fill().px(8).py(4).rounded(6).bg(palette.surface_2).children(|ui| {
            ui.text(format_args!("DOI  {}", paper.doi)).text_sm().mono().truncate();
        });
    }
    render_attachments_block(ui, paper, palette, actions);
    render_tags_and_folders_block(ui, state, paper, palette, actions);
    render_related_papers_block(ui, state, paper, palette, actions);
    render_abstract_and_notes_block(ui, state, paper, palette);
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

/// 渲染标签胶囊与文件夹归属开关。
fn render_tags_and_folders_block(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let is_dark = state.theme_preset.is_dark();
    if !paper.tags.is_empty() {
        ui.text("标签").text_sm().font_semibold().muted();
        ui.flow().w_fill().gap(4).children(|ui| {
            for tag in &paper.tags {
                let custom = state.tags.iter().find(|t| t.name == *tag).and_then(|t| t.color_hex);
                let (bg, fg) = tag_tint(tag, custom, is_dark);
                ui.row().px(7).py(2).rounded(999).bg(bg).children(|ui| {
                    ui.text(tag).text_sm().text_color(fg);
                });
            }
        });
    }
    if !state.folders.is_empty() {
        let border = ui.theme().border;
        ui.text("所在文件夹").text_sm().font_semibold().muted();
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
}

/// 渲染摘要与支持原生 Markdown 渲染的阅读笔记区（编辑/预览切换）。
fn render_abstract_and_notes_block(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
) {
    let border = ui.theme().border;
    ui.text("摘要").text_sm().font_semibold().muted();
    let abs = if paper.abstract_text.is_empty() { "暂无摘要" } else { &paper.abstract_text };
    ui.text(abs).text_sm();
    ui.row().w_fill().items_center().children(|ui| {
        ui.text("阅读笔记").text_sm().font_semibold().muted();
        ui.spacer();
        let mut mode = usize::from(state.notes_preview_mode);
        if ui.segmented(&mut mode).small().children(|g| {
            g.item(0, "编辑");
            g.item(1, "预览");
        }) {
            state.notes_preview_mode = mode == 1;
            if !state.notes_preview_mode {
                state.begin_inline_edit();
            }
        }
    });
    ui.column().w_fill().p(10).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        if paper.notes.is_empty() {
            ui.text("点击上方「编辑」使用 Markdown 记录研究问题与核心发现…").text_sm().muted();
        } else {
            render_markdown(ui, &paper.notes, palette);
        }
    });
}
