//! 目录右键菜单及新建表单。

use super::folder_keys::request_folder_delete;
use crate::integration_state::IntegrationAction;
use crate::research_view::t;
use crate::state::{UiAction, UiViewState};
use crate::state_actions::{FolderDropMode, SelectionAction};
use crate::state_types::FolderItemView;
use crate::theme::UiPalette;
use crate::{LibraryLocation, WorkspaceAction};
use cpui::{IconName, Ui};

/// 目录管理菜单，危险操作进入独立确认弹窗。
pub(super) fn attach_folder_context_menu(
    ui: &mut Ui<'_>,
    resp: &cpui::Response,
    folder: &FolderItemView,
    siblings: &[&FolderItemView],
    idx: usize,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    if resp.secondary_clicked() {
        state.folder_has_focus = true;
        state.folder_focus_id = Some(folder.id.clone());
    }
    let multi = state.selected_folders.contains(&folder.id) && state.selected_folders.len() > 1;
    ui.key(("folder-ctx", folder.id.as_str()), |ui| {
        ui.context_menu(resp).children(|ui| {
            if !multi {
                open_location_menu(ui, LibraryLocation::Folder(folder.id.clone()), state.language, actions);
                render_name_items(ui, folder, state);
                render_folder_content_items(ui, folder, state, actions);
                render_move_menu(ui, folder, siblings, idx, state.language, actions);
                ui.menu_separator();
            }
            render_delete_item(ui, folder, state, actions, multi);
        });
    });
}

/// 在新标签或新窗口打开指定目录或范围。
pub(super) fn open_location_menu(ui: &mut Ui<'_>, location: LibraryLocation, language: crate::UiLanguage, actions: &mut Vec<UiAction>) {
    if ui.menu_item(t(language, "在新标签页打开", "Open in new tab")).icon(IconName::Files).clicked() {
        actions.push(UiAction::Workspace(WorkspaceAction::OpenLocation(location.clone())));
    }
    if ui.menu_item(t(language, "在新窗口打开", "Open in new window")).icon(IconName::WindowRestore).clicked() {
        actions.push(UiAction::Workspace(WorkspaceAction::OpenLocationInNewWindow(location)));
    }
    ui.menu_separator();
}

/// 单目录菜单使用行绑定的真实目录标识。
fn render_folder_content_items(ui: &mut Ui<'_>, folder: &FolderItemView, state: &UiViewState, actions: &mut Vec<UiAction>) {
    if ui.menu_item(t(state.language, "在此导入文件夹…", "Import folder here…")).icon(IconName::Folder).clicked() {
        actions.push(UiAction::Selection(SelectionAction::ImportFolderInto(Some(folder.id.clone()))));
    }
    crate::export_target::export_menu(ui, state.language, || crate::ExportTarget::Folder(folder.id.clone()), actions);
    if ui.menu_item(t(state.language, "构建引文网络", "Build citation network")).clicked() {
        actions.push(UiAction::Integration(IntegrationAction::OpenCitationGraphForFolder(folder.id.clone())));
    }
}

/// 删除菜单统一打开冻结选区的目录确认。
fn render_delete_item(ui: &mut Ui<'_>, folder: &FolderItemView, state: &UiViewState, actions: &mut Vec<UiAction>, multi: bool) {
    let count = state.selected_folders.len();
    let label = if !multi { t(state.language, "删除文件夹", "Delete folder").into() }
        else if state.language == crate::UiLanguage::EnUs { format!("Delete {count} folders") }
        else { format!("删除 {count} 个文件夹") };
    if ui.menu_item(label).icon(IconName::Trash).danger().clicked() {
        request_folder_delete(state, &folder.id, actions);
    }
}

/// 子目录创建和重命名只设置各自草稿。
fn render_name_items(ui: &mut Ui<'_>, folder: &FolderItemView, state: &mut UiViewState) {
    if ui
        .menu_item(t(state.language, "新建子文件夹…", "New subfolder…"))
        .icon(IconName::FolderPlus)
        .clicked()
    {
        state.gov.new_folder_parent = Some(folder.id.clone());
        state.expanded_folders.insert(folder.id.clone());
        state.new_folder_open = true;
    }
    if ui.menu_item(t(state.language, "重命名文件夹…", "Rename folder…")).clicked() {
        state.gov.folder_rename = Some((folder.id.clone(), folder.name.clone()));
    }
}

/// 目录同级排序和移回根目录菜单。
fn render_move_menu(
    ui: &mut Ui<'_>,
    folder: &FolderItemView,
    siblings: &[&FolderItemView],
    idx: usize,
    lang: crate::UiLanguage,
    actions: &mut Vec<UiAction>,
) {
    if idx > 0 && ui.menu_item(t(lang, "上移一位", "Move up")).icon(IconName::ArrowUp).clicked() {
        push_move(
            actions,
            folder,
            Some(siblings[idx - 1]),
            FolderDropMode::Before,
        );
    }
    if idx + 1 < siblings.len() && ui.menu_item(t(lang, "下移一位", "Move down")).icon(IconName::ArrowDown).clicked()
    {
        push_move(
            actions,
            folder,
            Some(siblings[idx + 1]),
            FolderDropMode::After,
        );
    }
    if !folder.parent_id.is_empty() && ui.menu_item(t(lang, "移到根目录", "Move to root")).icon(IconName::Folder).clicked()
    {
        push_move(actions, folder, None, FolderDropMode::RootEnd);
    }
}

/// 根据来源目录、目标目录及移动方式加入操作队列。
fn push_move(
    actions: &mut Vec<UiAction>,
    folder: &FolderItemView,
    target: Option<&FolderItemView>,
    mode: FolderDropMode,
) {
    actions.push(UiAction::MoveFolder {
        source_id: folder.id.clone(),
        target_id: target.map(|f| f.id.clone()),
        mode,
    });
}

/// 新建目录父级由点击入口决定，取消不修改选择状态。
pub(super) fn render_new_folder_form(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border_strong;
    ui.column()
        .w_fill()
        .p(6)
        .gap(6)
        .rounded(7)
        .bg(palette.card_bg)
        .border(1, border)
        .children(|ui| {
            let submit = ui
                .text_input(&mut state.new_folder_name)
                .placeholder(t(state.language, "输入文件夹名称…", "Folder name…"))
                .w_fill()
                .small()
                .response()
                .submitted();
            render_form_buttons(ui, state, actions, submit);
        });
}

/// 处理新建目录表单的取消及有效名称提交。
fn render_form_buttons(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
    submit: bool,
) {
    ui.row().w_fill().gap(6).justify_end().children(|ui| {
        if ui
            .button(t(state.language, "取消", "Cancel"))
            .ghost()
            .small()
            .clicked()
        {
            state.new_folder_open = false;
            state.new_folder_name.clear();
            state.gov.new_folder_parent = None;
        }
        if (ui.button(t(state.language, "创建", "Create")).primary().small().clicked() || submit)
            && !state.new_folder_name.trim().is_empty()
        {
            let parent_id = state.gov.new_folder_parent.take().unwrap_or_default();
            actions.push(UiAction::CreateFolder {
                name: state.new_folder_name.trim().to_owned(),
                parent_id,
            });
            state.new_folder_name.clear();
            state.new_folder_open = false;
        }
    });
}
