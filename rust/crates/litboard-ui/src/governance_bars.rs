//! 文献表多选批量操作条与右侧详情面板「相关文献互链」区块渲染。

use crate::dialogs::sync_dialog_flag;
use crate::research_view::t;
use crate::right_panel::DetailSection;
#[path = "governance_bar_menus.rs"]
mod menus;
use menus::{bulk_export_menu, bulk_folder_menu, bulk_more_menu, bulk_tag_menu, open_edit};
use crate::governance_dialogs::bulk::render_bulk_enrich;
use crate::governance_types::{BulkField, GovAction, PaperBatchChange};
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::LibraryScope;
use crate::theme::{UiPalette, tag_tint};
use cpui::{Color, Font, FontWeight, IconName, Ui};

const TAG_SWATCHES: [u32; 7] = [0x2563eb, 0x059669, 0xd97706, 0xdc2626, 0x7c3aed, 0x0891b2, 0xdb2777];

/// 渲染文献表顶部的多选批量操作条（或回收站单条恢复/彻底删除栏）。
pub(crate) fn render_bulk_action_bar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let checked_n = state.gov.checked_ids.len();
    if checked_n > 0 {
        render_checked_bulk_bar(ui, state, checked_n, palette, actions);
        return;
    }
    if state.scope != LibraryScope::Trash {
        return;
    }
    let Some(paper) = state.selected_paper().cloned() else { return };
    let border = ui.theme().border;
    ui.row().w_fill().px(10).py(5).gap(6).items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        ui.text(format_args!("{}{}", palette.t("回收站已选：", "In Trash: "), truncate_str(&paper.title, 28))).text_sm().font_medium();
        ui.spacer();
        if ui.button(palette.t("恢复", "Restore")).icon(IconName::Undo).primary().small().clicked() {
            actions.push(UiAction::RestorePaper(paper.id.clone()));
        }
        if ui.button(palette.t("彻底删除", "Delete permanently")).icon(IconName::Trash).danger().small().clicked() {
            actions.push(UiAction::Governance(GovAction::RequestDelete { paper_id: Some(paper.id), permanent: true }));
        }
    });
}

/// 渲染「已选 N 篇」多选批量工具栏（常态与回收站分别提供对应批量操作）。
fn render_checked_bulk_bar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    checked_n: usize,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let width = (ui.available_width() - 22.0).max(0.0);
    let compact = width < file_controls_min_width(ui, palette);
    ui.flow().w_fill().px(10).py(5).gap_x(8).gap_y(4).items_center()
        .bg(palette.accent_soft).border(1, border).children(|ui| {
        render_selection_controls(ui, (checked_n, state.visible_papers.len()), width, palette, actions);
        if state.scope == LibraryScope::Trash {
            ui.flow().max_w(width).gap(4).items_center().children(|ui| render_trash_bulk_buttons(ui, state, actions));
        } else {
            render_normal_bulk_buttons(ui, state, (width, compact), palette, actions);
        }
    });
}

/// 固定计数的单行宽度并收拢选择操作。
fn render_selection_controls(ui: &mut Ui<'_>, (checked, visible): (usize, usize), width: f32, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let count = format!("{}{checked}{}", palette.t("已选 ", ""), palette.t(" 篇", " selected"));
    let font = Font::ui(ui.theme().font_size_sm).weight(FontWeight::SEMIBOLD);
    let count_width = ui.font_system().measure(font, &count).ceil() + 2.0;
    ui.flow().max_w(width).gap(3).items_center().children(|ui| {
        ui.text(count).w(count_width).text_sm().font_semibold().text_color(palette.accent_text);
        if ui.button(format!("{}({visible})", palette.t("全选", "All "))).ghost().small().clicked() {
            actions.push(UiAction::Governance(GovAction::SelectAllVisible));
        }
        if ui.button(palette.t("清空", "Clear")).ghost().small().clicked() {
            actions.push(UiAction::Governance(GovAction::ClearChecked));
        }
    });
}

/// 为回收站批量动作保留确认范围。
fn render_trash_bulk_buttons(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    if ui.button(t(state.language, "批量恢复", "Restore selected")).icon(IconName::Undo).primary().small().clicked() {
        actions.push(UiAction::Governance(GovAction::ApplyPaperChange {
            ids: state.gov.checked_ids.iter().cloned().collect(), change: PaperBatchChange::Restore,
        }));
    }
    if ui.button(t(state.language, "批量彻底删除", "Delete permanently")).icon(IconName::Trash).danger().small().clicked() {
        actions.push(UiAction::Governance(GovAction::RequestDelete { paper_id: None, permanent: true }));
    }
}

/// 常用命令按归类与编辑分组，窄栏收起次要动作。
fn render_normal_bulk_buttons(ui: &mut Ui<'_>, state: &mut UiViewState, (width, compact): (f32, bool), palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.flow().max_w(width).gap(3).items_center().children(|ui| {
        bulk_tag_menu(ui, state, actions);
        bulk_folder_menu(ui, state, actions);
    });
    ui.flow().max_w(width).gap(3).items_center().children(|ui| {
        if ui.button(palette.t("批量编辑", "Bulk edit")).icon(IconName::Edit).outline().small().clicked() {
            open_edit(state, BulkField::Status, actions);
        }
        render_bulk_enrich(ui, state, actions);
    });
    ui.flow().max_w(width).gap(3).items_center().children(|ui| {
        if !compact { ui.key("bulk-export", |ui| bulk_export_menu(ui, state, palette, actions)); }
        ui.key("bulk-more", |ui| bulk_more_menu(ui, state, palette, actions, compact));
        if !compact && ui.button(palette.t("删除", "Delete")).icon(IconName::Trash).danger().small().clicked() {
            actions.push(UiAction::Governance(GovAction::RequestDelete { paper_id: None, permanent: false }));
        }
    });
}

/// 估算归类与末尾操作同排所需的宽度。
fn file_controls_min_width(ui: &Ui<'_>, palette: &UiPalette) -> f32 {
    let theme = ui.theme();
    let font = Font::ui(theme.font_size_sm);
    let labels = [palette.t("加标签", "Tag"), palette.t("移入文件夹", "Folder"), palette.t("导出", "Export"),
        palette.t("更多", "More"), palette.t("删除", "Delete")];
    let adornment = theme.font_size_sm + 3.25 * theme.spacing + 2.0;
    labels.iter().map(|label| ui.font_system().measure(font, label) + adornment).sum::<f32>() + 20.0
}

/// 展示双向文献关联。
pub(crate) fn render_related_papers_block(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let title = palette.t("相关文献", "Related papers");
    let count = state.gov.selected_related.len();
    let heading = if count == 0 { title.to_owned() } else { format!("{title} ({count})") };
    let section = DetailSection::Related;
    let open = section.is_open(state);
    section.group(ui, |ui| {
        section.heading(ui, &heading, open, actions, |ui, _| {
            if ui.button(palette.t("关联", "Link")).icon(IconName::Link).ghost().small().tooltip(palette.t("添加或管理本库相关文献互链", "Manage links to related papers")).clicked() {
                state.gov.related_picker_open = true;
            }
        });
        if open && count > 0 { related_rows(ui, state, paper, palette, actions); }
    });
}

/// 渲染全库标签管理弹窗（重命名、合并标签、改色持久化与删除）。
pub(crate) fn render_tag_manager_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-tag-manager", |ui| {
        sync_dialog_flag(ui, "tag-manager", state.gov.tag_manager_open);
        ui.dialog("tag-manager").title(palette.t("标签管理", "Manage tags")).children(|ui| {
            ui.column().w(460).gap(10).children(|ui| {
                ui.text(palette.t("支持重命名、合并多标签、切换预设色（持久化到 SQLite tag_color_records）或删除标签。", "Rename, merge, recolor or delete tags in this library.")).text_sm().muted();
                render_tag_manager_list(ui, state, palette, actions);
                render_tag_manager_footer(ui, state, actions);
            });
        });
        if ui.dialog_dismissed("tag-manager") {
            state.gov.tag_manager_open = false;
        }
    });
}

/// 渲染标签列表行（勾选合并、色点调色板、重命名入口与删除）。
fn render_tag_manager_list(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let tags = state.tags.clone();
    ui.scroll().w_fill().max_h(260).gap(6).children(|ui| {
        if tags.is_empty() {
            ui.text(palette.t("当前文献库暂无标签。", "No tags in this library.")).text_sm().muted();
        }
        for tag in &tags {
            render_tag_row(ui, state, tag, palette, actions);
        }
    });
}

/// 渲染单行标签的 7 个预设颜色色点。
fn render_color_swatches(ui: &mut Ui<'_>, tag: &str, current: Option<u32>, actions: &mut Vec<UiAction>) {
    ui.row().gap(3).items_center().children(|ui| {
        for hex in TAG_SWATCHES {
            let border = if current == Some(hex) { ui.theme().foreground } else { Color::hex(hex) };
            let (_, resp) = ui.row().size(14, 14).rounded(999).bg(Color::hex(hex)).border(1, border).children_with_response(|_| {});
            if resp.clicked() {
                actions.push(UiAction::Governance(GovAction::SetTagColor { tag: tag.to_owned(), color_hex: hex }));
            }
        }
    });
}

/// 渲染标签管理底栏（行内重命名条、多选合并条与关闭按钮）。
fn render_tag_manager_footer(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    render_tag_rename(ui, state, actions);
    if state.gov.tag_merge_selected.len() >= 2 {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(format_args!("{} {} {}", t(state.language, t(state.language, "合并", "Merge"), "Merge"), state.gov.tag_merge_selected.len(), t(state.language, "个标签至", "tags into"))).text_sm().muted();
            ui.text_input(&mut state.gov.tag_merge_target).placeholder(t(state.language, "输入目标标签名…", "Target tag…")).w_fill().small();
            if ui.button(t(state.language, "合并", "Merge")).primary().small().clicked() {
                let sources: Vec<String> = state.gov.tag_merge_selected.iter().cloned().collect();
                let target = std::mem::take(&mut state.gov.tag_merge_target);
                state.gov.tag_merge_selected.clear();
                actions.push(UiAction::Governance(GovAction::MergeTags { sources, target }));
            }
        });
    }
    ui.row().w_fill().justify_end().children(|ui| {
        if ui.button(t(state.language, "关闭", "Close")).primary().small().clicked() {
            ui.close_dialog("tag-manager");
            state.gov.tag_manager_open = false;
        }
    });
}

/// 截断长标题避免撑宽操作栏或侧栏。
fn truncate_str(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}

/// 渲染已关联的文献。
fn related_rows(ui: &mut Ui<'_>, state: &mut UiViewState, paper: &PaperRowView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let related = state.gov.selected_related.clone();
    let width = (ui.available_width() - ui.theme().text_size(34)).max(0.0);
    for rel in &related {
        let yr = rel.year.map(|y| format!(" ({y})")).unwrap_or_default();
        let full = format!("{}{yr}", rel.title);
        let label = crate::ai_panel_composer::fit_label(ui, &full, width);
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.button(&label).link().small().tooltip(&full).clicked() {
                actions.push(UiAction::SelectPaper(Some(rel.id.clone())));
            }
            ui.spacer();
            if ui.button(palette.t("解除", "Unlink")).icon(IconName::Unlink).icon_only().ghost().small().tooltip(palette.t("解除双向互链", "Remove link in both directions")).clicked() {
                actions.push(UiAction::Governance(GovAction::UnlinkRelatedPaper {
                    source_id: paper.id.clone(),
                    target_id: rel.id.clone(),
                }));
            }
        });
    }
}

/// 显示单个标签的管理操作。
fn render_tag_row(ui: &mut Ui<'_>, state: &mut UiViewState, tag: &crate::state_types::TagSummaryView,
    palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let is_dark = state.theme_preset.is_dark();
    let mut checked = state.gov.tag_merge_selected.contains(&tag.name);
    let (bg, fg) = tag_tint(&tag.name, tag.color_hex, is_dark);
    ui.row().w_fill().px(8).py(5).gap(6).items_center().rounded(7).bg(palette.surface_2).children(|ui| {
        if ui.checkbox(&mut checked, "").changed() {
            if checked { state.gov.tag_merge_selected.insert(tag.name.clone()); } else { state.gov.tag_merge_selected.remove(&tag.name); }
        }
        ui.row().px(7).py(2).rounded(999).bg(bg).children(|ui| {
            ui.text(format_args!("{} ({})", tag.name, tag.count)).text_sm().text_color(fg).font_medium();
        });
        ui.spacer();
        render_color_swatches(ui, &tag.name, tag.color_hex, actions);
        if ui.button(palette.t("改名", "Rename")).ghost().small().clicked() {
            state.gov.tag_rename_from = tag.name.clone();
            state.gov.tag_rename_to = tag.name.clone();
        }
        if ui.button(t(state.language, "删除", "Delete")).icon(IconName::Trash).icon_only().ghost().small().tooltip(palette.t("删除此标签", "Delete tag")).clicked() {
            actions.push(UiAction::Governance(GovAction::DeleteTag(tag.name.clone())));
        }
    });
}

/// 输入标签新名称并确认。
fn render_tag_rename(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if !state.gov.tag_rename_from.is_empty() {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(format_args!("{}{}{}", t(state.language, "重命名「", "Rename “"), state.gov.tag_rename_from, t(state.language, "」为", "” to"))).text_sm().muted();
            ui.text_input(&mut state.gov.tag_rename_to).w_fill().small();
            if ui.button(t(state.language, "确认", "Confirm")).primary().small().clicked() {
                let from = std::mem::take(&mut state.gov.tag_rename_from);
                let to = std::mem::take(&mut state.gov.tag_rename_to);
                actions.push(UiAction::Governance(GovAction::RenameTag { from, to }));
            }
        });
    }
}
