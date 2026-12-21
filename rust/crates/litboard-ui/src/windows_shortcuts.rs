//! 全局 Windows 风格快捷键分发器（跨文献库、阅读器与引文图视图生效）。
//! 支持 `Ctrl+W`/`Ctrl+F4` 关标签、`Ctrl+Tab`/`Ctrl+1~9` 切标签、`Ctrl+Z/Y`、`Ctrl+,`、`Ctrl+F/N/O/B`、`F5`/`F11`。

#![forbid(unsafe_code)]

use crate::state::{UiAction, UiViewState};
use cpui::{Key, Shortcut, Ui};

/// 在顶层工作区每帧执行一次 Windows 标准全局快捷键检测。
pub fn handle_windows_global_shortcuts(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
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
    if ui.key_pressed(Key::F11) {
        state.reader_workbench.window_fullscreen = !state.reader_workbench.window_fullscreen;
        ui.set_fullscreen(state.reader_workbench.window_fullscreen);
        return true;
    }
    if ui.shortcut_pressed(Shortcut::command('w')) || ui.shortcut_pressed(Shortcut::command(Key::F4)) {
        return close_active_tab_or_drawer(state, actions);
    }
    if ui.shortcut_pressed(Shortcut::command(Key::Tab).shift())
        || ui.shortcut_pressed(Shortcut::command(Key::PageUp))
    {
        cycle_workspace_tab(state, -1, actions);
        return true;
    }
    if ui.shortcut_pressed(Shortcut::command(Key::Tab))
        || ui.shortcut_pressed(Shortcut::command(Key::PageDown))
    {
        cycle_workspace_tab(state, 1, actions);
        return true;
    }
    jump_tab_by_digit(ui, state, actions)
}

/// 关闭当前激活的阅读标签/引文图标签，若位于文献库则关闭快速详情抽屉或设置。
fn close_active_tab_or_drawer(state: &mut UiViewState, actions: &mut Vec<UiAction>) -> bool {
    if state.graph_view.open {
        state.graph_view.open = false;
        return true;
    }
    if let Some(tab_id) = state.active_tab_id.clone() {
        actions.push(UiAction::CloseReaderTab(tab_id));
        return true;
    }
    if state.settings_open {
        state.settings_open = false;
        return true;
    }
    if state.detail_drawer_open {
        state.detail_drawer_open = false;
        return true;
    }
    false
}

/// 按方向（`+1` / `-1`）在「文献库 + 已打开阅读标签」间循环切换。
fn cycle_workspace_tab(state: &mut UiViewState, delta: isize, actions: &mut Vec<UiAction>) {
    let total = 1 + state.reader_tabs.len();
    if total <= 1 {
        return;
    }
    let cur = match state.active_tab_id.as_deref() {
        None => 0usize,
        Some(id) => state.reader_tabs.iter().position(|t| t.id == id).map_or(0, |i| i + 1),
    };
    let next = ((cur as isize + delta).rem_euclid(total as isize)) as usize;
    state.graph_view.open = false;
    let target = if next == 0 { None } else { Some(state.reader_tabs[next - 1].id.clone()) };
    actions.push(UiAction::SelectTab(target));
}

/// 响应 `Ctrl+1..9` 精准直达标签（`1` 为文献库，`2..8` 为对应阅读标签，`9` 为末个标签）。
fn jump_tab_by_digit(ui: &Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) -> bool {
    for (idx, digit) in ['1', '2', '3', '4', '5', '6', '7', '8', '9'].into_iter().enumerate() {
        if !ui.shortcut_pressed(Shortcut::command(digit)) {
            continue;
        }
        state.graph_view.open = false;
        if idx == 0 {
            actions.push(UiAction::SelectTab(None));
        } else if idx == 8 {
            if let Some(last) = state.reader_tabs.last() {
                actions.push(UiAction::SelectTab(Some(last.id.clone())));
            }
        } else if let Some(tab) = state.reader_tabs.get(idx - 1) {
            actions.push(UiAction::SelectTab(Some(tab.id.clone())));
        }
        return true;
    }
    false
}

/// 处理设置、侧栏折叠与刷新快捷键（`Ctrl+,`、`Ctrl+B`、`Ctrl+\`、`F5`、`Ctrl+R`）。
fn handle_workspace_panel_shortcuts(
    ui: &Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) -> bool {
    if ui.shortcut_pressed(Shortcut::command(',')) {
        state.settings_open = !state.settings_open;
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
    let typing = state.search_focused || state.reader_workbench.inline_text_focused || state.detail_editing || state.new_folder_open;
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
        } else if ui.shortcut_pressed(Shortcut::command('n')) {
            state.add_dialog_open = true;
        } else if ui.shortcut_pressed(Shortcut::command('o')) {
            actions.push(UiAction::RequestImportDialog);
        } else if ui.key_pressed(Key::Escape) && state.detail_drawer_open {
            state.detail_drawer_open = false;
        }
    }
}
