//! 全局 Windows 风格快捷键分发器（跨文献库、阅读器与引文图视图生效）。
//! 支持 `Ctrl+W`/`Ctrl+F4` 关标签、`Ctrl+Tab`/`Ctrl+1~9` 切标签、`Ctrl+Z/Y`、`Ctrl+,`、`Ctrl+F/N/O/B`、`F5`/`F11`。

#![forbid(unsafe_code)]

use crate::state::{UiAction, UiViewState};
use crate::WorkspaceAction;
use cpui::{Key, Shortcut, Ui};

/// 给标签快捷键独占翻页键事件。
pub(crate) fn reserve_tab_navigation(ui: &mut Ui<'_>, state: &UiViewState) {
    if text_input_active(state) || crate::shortcuts_handler::dialog_open(ui, state) { return; }
    for key in [Key::PageUp, Key::PageDown] {
        if ui.shortcut_pressed(Shortcut::command(key)) { ui.take_key(key); }
    }
}

/// 在顶层工作区每帧执行一次 Windows 标准全局快捷键检测。
pub fn handle_windows_global_shortcuts(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    if ui.shortcut_pressed(Shortcut::command('q')) {
        actions.push(UiAction::Workspace(WorkspaceAction::QuitApplication));
        return;
    }
    if handle_tab_and_window_shortcuts(ui, state, actions) {
        return;
    }
    if handle_workspace_panel_shortcuts(ui, state, actions) {
        return;
    }
    handle_edit_and_library_cmd_shortcuts(ui, state, actions);
}

/// 处理标签页关闭/切换（`Ctrl+W`/`Ctrl+F4`/`Ctrl+Tab`/`Ctrl+1..9`）与全屏（`F11`）。
fn handle_tab_and_window_shortcuts(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) -> bool {
    if ui.key_pressed(Key::F11) { return toggle_fullscreen(ui, state); }
    if text_input_active(state) || ui.is_dialog_open(crate::workspace_view::LIST_DIALOG) {
        return false;
    }
    if ui.shortcut_pressed(Shortcut::command('w')) || ui.shortcut_pressed(Shortcut::command(Key::F4)) {
        if !state.settings_open && !state.detail_drawer_open && crate::shortcuts_handler::dialog_open(ui, state) {
            return false;
        }
        return close_active_tab_or_drawer(state, actions);
    }
    if crate::shortcuts_handler::dialog_open(ui, state) {
        return false;
    }
    if let Some(action) = workspace_command(ui) {
        actions.push(UiAction::Workspace(action));
        return true;
    }
    if ui.shortcut_pressed(Shortcut::command(';')) {
        ui.open_dialog(crate::workspace_view::LIST_DIALOG);
        return true;
    }
    jump_tab_by_digit(ui, state, actions)
}

/// 切换该窗口的全屏状态。
fn toggle_fullscreen(ui: &mut Ui<'_>, state: &mut UiViewState) -> bool {
    state.reader_workbench.window_fullscreen = !state.reader_workbench.window_fullscreen;
    ui.set_fullscreen(state.reader_workbench.window_fullscreen);
    true
}

/// 识别工作区的创建、恢复与顺序切换。
fn workspace_command(ui: &Ui<'_>) -> Option<WorkspaceAction> {
    if ui.shortcut_pressed(Shortcut::command('t').shift()) {
        return Some(WorkspaceAction::ReopenClosed);
    }
    if ui.shortcut_pressed(Shortcut::command('t')) {
        return Some(WorkspaceAction::NewLibrary);
    }
    if ui.shortcut_pressed(Shortcut::command('n')) {
        return Some(WorkspaceAction::NewWindow);
    }
    if ui.shortcut_pressed(Shortcut::command(Key::Tab).shift())
        || ui.shortcut_pressed(Shortcut::command(Key::PageUp))
    {
        return Some(WorkspaceAction::Cycle(-1));
    }
    if ui.shortcut_pressed(Shortcut::command(Key::Tab))
        || ui.shortcut_pressed(Shortcut::command(Key::PageDown))
    {
        return Some(WorkspaceAction::Cycle(1));
    }
    None
}

/// 保护检索、阅读、笔记与助手的输入。
fn text_input_active(state: &UiViewState) -> bool {
    state.search_focused && matches!(state.workspace.active(), Some(crate::WorkspaceTab::Library(_)))
        || state.reader_workbench.inline_text_focused
        || state.agent.editor_focused
        || state.detail_editing
        || state.new_folder_open
}

/// 关闭设置、标签或详情抽屉。
fn close_active_tab_or_drawer(state: &mut UiViewState, actions: &mut Vec<UiAction>) -> bool {
    if state.settings_open {
        actions.push(UiAction::CloseSettings);
        return true;
    }
    if state.graph_view.open {
        state.graph_view.open = false;
        return true;
    }
    if state.integrations.discovery.open {
        state.integrations.discovery.open = false;
        return true;
    }
    if state.detail_drawer_open {
        state.detail_drawer_open = false;
        return true;
    }
    if state.workspace.active().is_none() { return false; }
    actions.push(UiAction::Workspace(WorkspaceAction::CloseFocused));
    true
}

/// 按序号选择焦点窗格的标签。
fn jump_tab_by_digit(ui: &Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) -> bool {
    for (idx, digit) in ['1', '2', '3', '4', '5', '6', '7', '8', '9'].into_iter().enumerate() {
        if !ui.shortcut_pressed(Shortcut::command(digit)) {
            continue;
        }
        let tabs = state.workspace.focused_tabs();
        let target = if idx == 8 { tabs.last() } else { tabs.get(idx) };
        if let Some(tab) = target {
            actions.push(UiAction::Workspace(WorkspaceAction::Select(tab.clone())));
        }
        return true;
    }
    false
}

/// 处理设置、侧栏及刷新快捷键。
fn handle_workspace_panel_shortcuts(
    ui: &Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) -> bool {
    if ui.shortcut_pressed(Shortcut::command(',')) {
        if state.settings_open { actions.push(UiAction::CloseSettings); }
        else { state.settings_open = true; }
        return true;
    }
    if ui.shortcut_pressed(Shortcut::command('b')) && !ui.input().shift {
        actions.push(UiAction::ToggleLeftSidebar);
        return true;
    }
    if ui.shortcut_pressed(Shortcut::command('\\')) {
        actions.push(UiAction::ToggleRightSidebar);
        return true;
    }
    if ui.key_pressed(Key::F5) || ui.shortcut_pressed(Shortcut::command('r')) {
        actions.push(UiAction::TriggerSyncCheck);
        return true;
    }
    false
}

/// 处理全局撤销/重做与文献库 Windows 常用组合键（`Ctrl+Z/Y`、`Ctrl+F/N/O`、`Esc`）。
fn handle_edit_and_library_cmd_shortcuts(
    ui: &Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    let typing = text_input_active(state);
    if !typing {
        if ui.shortcut_pressed(Shortcut::command('z').shift()) || ui.shortcut_pressed(Shortcut::command('y')) {
            if state.can_redo { actions.push(UiAction::Redo); }
            return;
        }
        if ui.shortcut_pressed(Shortcut::command('z')) {
            if state.can_undo { actions.push(UiAction::Undo); }
            return;
        }
    }
    if state.active_tab_id.is_none() && !state.graph_view.open && !state.settings_open {
        if ui.shortcut_pressed(Shortcut::command('f')) {
            state.reader_workbench.focus_search_requested = true;
            if state.workspace.active().is_none() {
                actions.push(UiAction::Workspace(WorkspaceAction::NewLibrary));
            }
        } else if ui.shortcut_pressed(Shortcut::command('o')) {
            actions.push(UiAction::RequestImportDialog);
        } else if ui.key_pressed(Key::Escape) && state.detail_drawer_open {
            state.detail_drawer_open = false;
        }
    }
}
