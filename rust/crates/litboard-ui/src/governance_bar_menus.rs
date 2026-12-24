//! 文献批量操作栏的标签、字段与目录菜单。

use crate::governance_types::{BulkField, GovAction};
use crate::state::{UiAction, UiViewState};
use crate::{ExportFormat, ExportTarget, IntegrationAction, UiPalette};
use cpui::{Align, IconName, Ui};

/// 为勾选的文献添加标签。
pub(super) fn bulk_tag_menu(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let tag_btn = ui.button(crate::research_view::t(state.language, "加标签", "Tag")).icon(IconName::Tag).ghost().small().response();
    let tags = &state.tags;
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
            if ui.menu_item(crate::research_view::t(state.language, "批量编辑/自定义标签…", "Edit or add tags…")).icon(IconName::Edit).clicked() {
                open_edit(state, BulkField::AddTags, actions);
            }
        });
    });
}

/// 打开编辑前冻结已勾选的文献。
pub(super) fn open_edit(state: &UiViewState, field: BulkField, actions: &mut Vec<UiAction>) {
    actions.push(UiAction::Governance(GovAction::BeginPaperEdit {
        ids: state.gov.checked_ids.iter().cloned().collect(), field,
    }));
}

/// 为勾选的文献指定文件夹。
pub(super) fn bulk_folder_menu(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let folder_btn = ui.button(crate::research_view::t(state.language, "移入文件夹", "Folder")).icon(IconName::FolderPlus).ghost().small().response();
    let folders = &state.folders;
    ui.key("bulk-folder-menu", |ui| {
        ui.dropdown_menu(&folder_btn).children(|ui| {
            if folders.is_empty() {
                let _ = ui.menu_item(crate::research_view::t(state.language, "暂无文件夹", "No folders")).disabled(true);
            }
            for f in folders {
                if ui.menu_item(&f.name).icon(IconName::Folder).clicked() {
                    actions.push(UiAction::Governance(GovAction::BulkAddToFolder(f.id.clone())));
                }
            }
        });
    });
}

/// 展开当前勾选范围的导出菜单。
pub(super) fn bulk_export_menu(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let button = ui.button(palette.t("导出", "Export")).icon(IconName::Download).ghost().small().response();
    ui.dropdown_menu(&button).align(Align::End).children(|ui| render_export_items(ui, state, palette, actions));
}

/// 提供文献格式、文件保存和主 PDF 导出。
fn render_export_items(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    for (label, format) in [
        (palette.t("复制 BibTeX", "Copy BibTeX"), ExportFormat::Bibtex),
        (palette.t("复制 RIS", "Copy RIS"), ExportFormat::Ris),
    ] {
        if ui.menu_item(label).icon(IconName::Copy).clicked() {
            actions.push(UiAction::Governance(GovAction::BulkExport(format)));
        }
    }
    ui.menu_separator();
    if ui.menu_item(palette.t("保存到文件…", "Save to file…")).icon(IconName::Save).clicked() {
        state.export_target = ExportTarget::Checked;
        state.export_dialog_open = true;
        actions.push(UiAction::SelectExportFormat(ExportFormat::Bibtex));
    }
    if ui.menu_item(palette.t("导出 PDF", "Export PDFs")).icon(IconName::Download).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::RequestPdfExport));
    }
}

/// 集中次要操作，窄栏也可导出和删除。
pub(super) fn bulk_more_menu(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, compact: bool) {
    let button = ui.button(palette.t("更多", "More")).icon(IconName::More).ghost().small().response();
    ui.dropdown_menu(&button).align(Align::End).children(|ui| {
        if ui.menu_item(palette.t("重命名 PDF", "Rename PDF")).icon(IconName::FileText).clicked() {
            actions.push(UiAction::Governance(GovAction::RequestBulkPdfRename(state.gov.checked_ids.iter().cloned().collect())));
        }
        if ui.menu_item(palette.t("建索引", "Index")).icon(IconName::FileSearch).clicked()
            && let Some(first) = state.gov.checked_ids.iter().next().cloned()
        {
            actions.push(UiAction::BuildPaperFulltext(first));
        }
        if compact {
            ui.submenu(palette.t("导出", "Export")).icon(IconName::Download)
                .children(|ui| render_export_items(ui, state, palette, actions));
            ui.menu_separator();
            if ui.menu_item(palette.t("移入回收站", "Move to Trash")).icon(IconName::Trash).danger().clicked() {
                actions.push(UiAction::Governance(GovAction::RequestDelete { paper_id: None, permanent: false }));
            }
        }
    });
}
