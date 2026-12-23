//! 文献表多选批量操作条与右侧详情面板「相关文献互链」区块渲染。

use crate::dialogs::sync_dialog_flag;
use crate::governance_types::GovAction;
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::{ExportFormat, LibraryScope};
use crate::theme::{UiPalette, tag_tint};
use cpui::{Color, IconName, Ui};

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
        ui.text(format_args!("回收站已选：{}", truncate_str(&paper.title, 28))).text_sm().font_medium();
        ui.spacer();
        if ui.button("恢复").icon(IconName::Undo).primary().small().clicked() {
            actions.push(UiAction::RestorePaper(paper.id.clone()));
        }
        if ui.button("彻底删除").icon(IconName::Trash).danger().small().clicked() {
            actions.push(UiAction::PurgePaper(paper.id));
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
    let visible_n = state.visible_papers.len();
    ui.row().w_fill().px(10).py(5).gap(5).items_center().bg(palette.accent_soft).border(1, border).children(|ui| {
        ui.text(format_args!("已选 {checked_n} 篇")).text_sm().font_semibold().text_color(palette.accent_text);
        if ui.button(format!("全选({visible_n})")).ghost().small().clicked() {
            actions.push(UiAction::Governance(GovAction::SelectAllVisible));
        }
        if ui.button("清空").ghost().small().clicked() {
            actions.push(UiAction::Governance(GovAction::ClearChecked));
        }
        ui.spacer();
        if state.scope == LibraryScope::Trash {
            render_trash_bulk_buttons(ui, actions);
        } else {
            render_normal_bulk_buttons(ui, state, actions);
        }
    });
}

/// 渲染回收站模式下的批量恢复与批量彻底删除按钮。
fn render_trash_bulk_buttons(ui: &mut Ui<'_>, actions: &mut Vec<UiAction>) {
    if ui.button("批量恢复").icon(IconName::Undo).primary().small().clicked() {
        actions.push(UiAction::Governance(GovAction::BulkRestore));
    }
    if ui.button("批量彻底删除").icon(IconName::Trash).danger().small().clicked() {
        actions.push(UiAction::Governance(GovAction::BulkPurge));
    }
}

/// 渲染常规模式下的批量加标签、移入文件夹、批量编辑、批量导出与软删除按钮。
fn render_normal_bulk_buttons(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    let tag_btn = ui.button("加标签").icon(IconName::Tag).ghost().small().response();
    let tags = state.tags.clone();
    ui.key("bulk-tag-menu", |ui| {
        ui.dropdown_menu(&tag_btn).children(|ui| {
            for t in tags.iter().take(12) {
                if ui.menu_item(&t.name).icon(IconName::Tag).clicked() {
                    actions.push(UiAction::Governance(GovAction::BulkAddTag(t.name.clone())));
                }
            }
            if !tags.is_empty() {
                ui.menu_separator();
            }
            if ui.menu_item("批量编辑/自定义标签…").icon(IconName::Edit).clicked() {
                state.gov.bulk_edit_open = true;
            }
        });
    });
    let folder_btn = ui.button("移入文件夹").icon(IconName::FolderPlus).ghost().small().response();
    let folders = state.folders.clone();
    ui.key("bulk-folder-menu", |ui| {
        ui.dropdown_menu(&folder_btn).children(|ui| {
            if folders.is_empty() {
                let _ = ui.menu_item("暂无文件夹").disabled(true);
            }
            for f in &folders {
                if ui.menu_item(&f.name).icon(IconName::Folder).clicked() {
                    actions.push(UiAction::Governance(GovAction::BulkAddToFolder(f.id.clone())));
                }
            }
        });
    });
    if ui.button("批量编辑").icon(IconName::Edit).outline().small().clicked() {
        state.gov.bulk_edit_open = true;
    }
    if ui.button("重命名 PDF").icon(IconName::FileText).ghost().small().tooltip("按模板批量重命名本地 PDF 文件").clicked() {
        state.gov.bulk_rename_open = true;
    }
    if ui.button("建索引").icon(IconName::FileSearch).ghost().small().tooltip("在后台为已选文献构建全文索引").clicked()
        && let Some(first) = state.gov.checked_ids.iter().next().cloned()
    {
        actions.push(UiAction::BuildPaperFulltext(first));
    }
    if ui.button("BibTeX").icon(IconName::Upload).ghost().small().tooltip("批量导出已选 BibTeX").clicked() {
        actions.push(UiAction::Governance(GovAction::BulkExport(ExportFormat::Bibtex)));
    }
    if ui.button("RIS").icon(IconName::FileText).ghost().small().tooltip("批量导出已选 RIS").clicked() {
        actions.push(UiAction::Governance(GovAction::BulkExport(ExportFormat::Ris)));
    }
    if ui.button("删除").icon(IconName::Trash).danger().small().clicked() {
        actions.push(UiAction::Governance(GovAction::BulkSoftDelete));
    }
}

/// 展示双向文献关联。
pub(crate) fn render_related_papers_block(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    paper: &PaperRowView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().items_center().children(|ui| {
        ui.text(format_args!("{} ({})", palette.t("相关文献","Related papers"), state.gov.selected_related.len())).text_sm().font_semibold().muted();
        ui.spacer();
        if ui.button(palette.t("关联", "Link")).icon(IconName::Link).ghost().small().tooltip("添加或管理本库相关文献互链").clicked() {
            state.gov.related_picker_open = true;
        }
    });
    if state.gov.selected_related.is_empty() {
        ui.text(palette.t("暂无关联文献，点击「关联」建立双向互链。", "Choose Link to connect related papers.")).text_sm().muted();
        return;
    }
    related_rows(ui, state, paper, palette, actions);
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
        ui.dialog("tag-manager").title("标签管理").children(|ui| {
            ui.column().w(460).gap(10).children(|ui| {
                ui.text("支持重命名、合并多标签、切换预设色（持久化到 SQLite tag_color_records）或删除标签。").text_sm().muted();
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
    let is_dark = state.theme_preset.is_dark();
    let tags = state.tags.clone();
    ui.scroll().w_fill().max_h(260).gap(6).children(|ui| {
        if tags.is_empty() {
            ui.text("当前文献库暂无标签。").text_sm().muted();
        }
        for tag in &tags {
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
                if ui.button("改名").ghost().small().clicked() {
                    state.gov.tag_rename_from = tag.name.clone();
                    state.gov.tag_rename_to = tag.name.clone();
                }
                if ui.button("删除").icon(IconName::Trash).icon_only().ghost().small().tooltip("删除此标签").clicked() {
                    actions.push(UiAction::Governance(GovAction::DeleteTag(tag.name.clone())));
                }
            });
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
    if !state.gov.tag_rename_from.is_empty() {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(format_args!("重命名「{}」为", state.gov.tag_rename_from)).text_sm().muted();
            ui.text_input(&mut state.gov.tag_rename_to).w_fill().small();
            if ui.button("确认").primary().small().clicked() {
                let from = std::mem::take(&mut state.gov.tag_rename_from);
                let to = std::mem::take(&mut state.gov.tag_rename_to);
                actions.push(UiAction::Governance(GovAction::RenameTag { from, to }));
            }
        });
    }
    if state.gov.tag_merge_selected.len() >= 2 {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(format_args!("合并 {} 个标签至", state.gov.tag_merge_selected.len())).text_sm().muted();
            ui.text_input(&mut state.gov.tag_merge_target).placeholder("输入目标标签名…").w_fill().small();
            if ui.button("合并").primary().small().clicked() {
                let sources: Vec<String> = state.gov.tag_merge_selected.iter().cloned().collect();
                let target = std::mem::take(&mut state.gov.tag_merge_target);
                state.gov.tag_merge_selected.clear();
                actions.push(UiAction::Governance(GovAction::MergeTags { sources, target }));
            }
        });
    }
    ui.row().w_fill().justify_end().children(|ui| {
        if ui.button("关闭").primary().small().clicked() {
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
    for rel in &related {
        ui.row().w_fill().px(8).py(4).gap(6).items_center().rounded(7).bg(palette.surface_2).children(|ui| {
            let yr = rel.year.map(|y| format!(" ({y})")).unwrap_or_default();
            let label = format!("{}{yr}", truncate_str(&rel.title, 26));
            if ui.button(&label).link().small().clicked() {
                actions.push(UiAction::SelectPaper(Some(rel.id.clone())));
            }
            ui.spacer();
            if ui.button("解除").icon(IconName::Unlink).icon_only().ghost().small().tooltip("解除双向互链").clicked() {
                actions.push(UiAction::Governance(GovAction::UnlinkRelatedPaper {
                    source_id: paper.id.clone(),
                    target_id: rel.id.clone(),
                }));
            }
        });
    }
}
