//! 内置文献范围的右键菜单与集合操作。

use crate::research_view::t;
use crate::state::{UiAction, UiViewState};
use crate::state_actions::SelectionAction;
use crate::state_types::LibraryScope;
use cpui::{IconName, Response, Ui};

/// 右击切换范围，菜单作用于该内置视图。
pub(super) fn attach_scope_menu(ui: &mut Ui<'_>, response: &Response, scope: LibraryScope, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if response.secondary_clicked() && (state.scope != scope || state.selected_folder.is_some()) {
        actions.push(UiAction::SelectScope(scope));
    }
    ui.context_menu(response).children(|ui| {
        super::folder_forms::open_location_menu(ui, crate::LibraryLocation::Scope(scope), state.language, actions);
        if scope == LibraryScope::Trash {
            render_trash_items(ui, state, actions);
        } else {
            render_active_items(ui, scope, state, actions);
        }
    });
}

/// 批量回收操作由确认框冻结对应文献。
fn render_trash_items(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let language = state.language;
    let empty = state.stats.trash_count == 0;
    if ui.menu_item(t(language, "恢复全部", "Restore all")).disabled(empty).clicked() {
        actions.push(UiAction::Selection(SelectionAction::RequestTrashScope { permanent: false }));
    }
    if ui.menu_item(t(language, "清空回收站", "Empty trash")).icon(IconName::Trash).disabled(empty).danger().clicked() {
        actions.push(UiAction::Selection(SelectionAction::RequestTrashScope { permanent: true }));
    }
}

/// 活跃视图提供图谱、根级新建和导入。
fn render_active_items(ui: &mut Ui<'_>, scope: LibraryScope, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let language = state.language;
    crate::export_target::export_menu(ui, language, || crate::ExportTarget::Scope(scope), actions);
    if ui.menu_item(t(language, "构建引文网络", "Build citation network")).clicked() {
        actions.push(UiAction::Selection(SelectionAction::OpenScopeGraph(scope)));
    }
    ui.menu_separator();
    if ui.menu_item(t(language, "新建文件夹…", "New folder…")).icon(IconName::FolderPlus).clicked() {
        state.gov.new_folder_parent = None;
        state.new_folder_open = true;
    }
    if ui.menu_item(t(language, "导入文件夹…", "Import folder…")).icon(IconName::Folder).clicked() {
        actions.push(UiAction::Selection(SelectionAction::ImportFolderInto(None)));
    }
}
