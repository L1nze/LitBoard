//! 文献库全局单键与可自定义组合快捷键分发器（对齐 Electron `js/app.js:5586-5625`）。
//! 在无文本输入框聚焦、无弹窗打开且位于文献库视图时响应 `/`、`j/k`、`Shift+↑/↓`、`x`、`s`、`n`、`e`、`Delete`、`Ctrl+A`、`?` 与自定义键位。

#![forbid(unsafe_code)]

use crate::governance_types::GovAction;
use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::state_types::LibraryScope;
use cpui::{Key, Shortcut, Ui};

/// 解析用户配置的快捷键字符串（兼容 `Ctrl+Shift+P` 与 `ctrl-shift-p` 格式）。
pub fn parse_shortcut_spec(spec: &str) -> Option<Shortcut> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed
        .split(['+', '-'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => "ctrl".to_owned(),
            "cmd" | "command" | "meta" | "super" => "mod".to_owned(),
            other => other.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("-");
    Shortcut::parse(&normalized)
}

/// 判断当前是否应阻断文献库全局快捷键（文本输入聚焦、任意弹窗打开或处于非文献库视图）。
pub fn is_library_shortcuts_blocked(ui: &Ui<'_>, state: &UiViewState) -> bool {
    state.active_tab_id.is_some()
        || state.graph_view.open
        || state.search_focused
        || state.reader_workbench.inline_text_focused
        || state.detail_editing
        || state.new_folder_open
        || state.gov.save_search_open
        || state.detail_drawer_open
        || state.settings_open
        || state.add_dialog_open
        || state.cite_dialog_open
        || state.export_dialog_open
        || state.paste_dialog_open
        || state.search_help_open
        || state.bridge_dialog_open
        || state.close_confirm_open
        || state.integrations.word.open
        || state.integrations.graph.open
        || state.sync_dialogs.remote_plan_open
        || state.sync_dialogs.conflict_report_open
        || state.gov.any_dialog_open()
        || ui.is_dialog_open("confirm-delete")
}

/// 在文献库视图执行全局快捷键检测并产出对应 `UiAction` 或状态变更。
pub fn handle_global_library_shortcuts(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    if is_library_shortcuts_blocked(ui, state) {
        return;
    }
    if handle_configurable_and_mod_shortcuts(ui, state, actions) {
        return;
    }
    if handle_shift_range_selection(ui, state, actions) {
        return;
    }
    if ui.input().command {
        return;
    }
    handle_single_key_shortcuts(ui, state, actions);
}

/// 处理可自定义组合键（仅看 PDF / bibkey 检索）与 `Ctrl+A` 全选。
fn handle_configurable_and_mod_shortcuts(
    ui: &Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) -> bool {
    let pdf_sc = parse_shortcut_spec(&state.settings.shortcut_pdf_only)
        .unwrap_or_else(|| Shortcut::command('p').shift());
    if matches_shortcut(ui, pdf_sc) {
        let next = toggle_pdf_only_query(&state.search_query);
        state.search_query = next.clone();
        actions.push(UiAction::SearchChanged(next));
        return true;
    }
    let bib_sc = parse_shortcut_spec(&state.settings.shortcut_bibkey)
        .unwrap_or_else(|| Shortcut::command('b').shift());
    if matches_shortcut(ui, bib_sc) {
        state.gov.bibkey_search_open = true;
        return true;
    }
    if ui.key_pressed(Key::SelectAll) || matches_shortcut(ui, Shortcut::command('a')) {
        actions.push(UiAction::Governance(GovAction::SelectAllVisible));
        return true;
    }
    false
}

/// 处理 `Shift+Down` / `Shift+Up` 连续区间多选（写入 `gov.checked_ids`）。
fn handle_shift_range_selection(
    ui: &Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) -> bool {
    if state.visible_papers.is_empty() {
        return false;
    }
    let shift_down = ui.shortcut_pressed(Shortcut::new(Key::Down).shift())
        || (ui.input().shift && ui.key_pressed(Key::Down));
    let shift_up = ui.shortcut_pressed(Shortcut::new(Key::Up).shift())
        || (ui.input().shift && ui.key_pressed(Key::Up));
    if shift_down {
        move_selection(state, 1, true, actions);
        return true;
    }
    if shift_up {
        move_selection(state, -1, true, actions);
        return true;
    }
    false
}

/// 处理无修饰符单键快捷键（`/`、`j`、`k`、`x`、`s`、`n`、`e`、`Delete`、`?`）。
fn handle_single_key_shortcuts(
    ui: &Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    if pressed_char(ui, '/') && !ui.input().shift {
        state.search_focused = true;
        state.reader_workbench.focus_search_requested = true;
    } else if pressed_char(ui, '?') || ui.shortcut_pressed(Shortcut::new('/').shift()) {
        state.gov.shortcuts_open = true;
    } else if pressed_char(ui, 'j') {
        move_selection(state, 1, ui.input().shift, actions);
    } else if pressed_char(ui, 'k') {
        move_selection(state, -1, ui.input().shift, actions);
    } else if pressed_char(ui, 'x') {
        if let Some(id) = state.selected_paper().map(|p| p.id.clone()) {
            actions.push(UiAction::Governance(GovAction::ToggleCheckPaper(id)));
        }
    } else if pressed_char(ui, 's') {
        toggle_selected_status(state, actions);
    } else if pressed_char(ui, 'n') {
        state.add_dialog_open = true;
    } else if pressed_char(ui, 'e') {
        actions.push(UiAction::Integration(IntegrationAction::StartBatchEnrich));
    } else if ui.key_pressed(Key::Delete) {
        trigger_delete_shortcut(state, actions);
    }
}

/// 上下移动当前选中文献行；`extend_range=true` 时同步勾选区间行到 `gov.checked_ids`。
fn move_selection(
    state: &mut UiViewState,
    delta: isize,
    extend_range: bool,
    actions: &mut Vec<UiAction>,
) {
    let len = state.visible_papers.len();
    if len == 0 {
        return;
    }
    let prev = state.selected_row.unwrap_or(0);
    let next = if delta > 0 { (prev + 1).min(len - 1) } else { prev.saturating_sub(1) };
    if extend_range {
        state.gov.checked_ids.insert(state.visible_papers[prev].id.clone());
        state.gov.checked_ids.insert(state.visible_papers[next].id.clone());
    }
    state.selected_row = Some(next);
    actions.push(UiAction::SelectPaper(Some(state.visible_papers[next].id.clone())));
}

/// 切换当前选中文献的阅读状态（`unread` ↔ `reading`）。
fn toggle_selected_status(state: &UiViewState, actions: &mut Vec<UiAction>) {
    let Some(paper) = state.selected_paper() else { return };
    let next_status = if paper.status == "reading" { "unread" } else { "reading" };
    actions.push(UiAction::SetPaperStatus(paper.id.clone(), next_status.to_owned()));
}

/// 触发 `Delete` 软删除快捷键（非回收站视图下优先批量删除已勾选，否则删除当前行）。
fn trigger_delete_shortcut(state: &UiViewState, actions: &mut Vec<UiAction>) {
    if state.scope == LibraryScope::Trash {
        return;
    }
    if !state.gov.checked_ids.is_empty() {
        actions.push(UiAction::Governance(GovAction::BulkSoftDelete));
    } else if let Some(paper) = state.selected_paper() {
        actions.push(UiAction::ConfirmDeletePaper(paper.id.clone()));
    }
}

/// 切换检索词中的 `has:pdf` 条件（对齐 Electron `togglePdfAttachmentSearch`）。
pub fn toggle_pdf_only_query(current: &str) -> String {
    let tokens: Vec<&str> = current.split_whitespace().collect();
    if tokens.iter().any(|t| t.eq_ignore_ascii_case("has:pdf")) {
        tokens.into_iter().filter(|t| !t.eq_ignore_ascii_case("has:pdf")).collect::<Vec<_>>().join(" ")
    } else if current.trim().is_empty() {
        "has:pdf".into()
    } else {
        format!("{} has:pdf", current.trim())
    }
}

/// 检查 `Shortcut`（兼顾 `ctrl` 与 `mod` 跨平台映射）是否在本帧触发。
fn matches_shortcut(ui: &Ui<'_>, sc: Shortcut) -> bool {
    if ui.shortcut_pressed(sc) {
        return true;
    }
    if sc.mods.ctrl && !sc.mods.cmd {
        let mut alt = Shortcut::command(sc.key);
        if sc.mods.shift { alt = alt.shift(); }
        if sc.mods.alt { alt = alt.alt(); }
        return ui.shortcut_pressed(alt);
    }
    false
}

/// 检查单个字符键是否在本帧被按下（兼容 `Shortcut` 与纯文本输入事件）。
fn pressed_char(ui: &Ui<'_>, ch: char) -> bool {
    let lower = ch.to_ascii_lowercase();
    if ui.shortcut_pressed(Shortcut::new(lower)) {
        return true;
    }
    if ch == '?' && ui.shortcut_pressed(Shortcut::new('?').shift()) {
        return true;
    }
    ui.input().text.chars().any(|c| c.eq_ignore_ascii_case(&ch))
}
