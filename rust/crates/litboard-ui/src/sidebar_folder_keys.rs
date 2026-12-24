//! 侧栏目录键盘导航与焦点可见性。

use crate::state::{UiAction, UiViewState};
use crate::state_actions::SelectionAction;
use crate::state_types::FolderItemView;
use cpui::{Key, Response, Ui};
use std::collections::BTreeSet;

/// 在目录焦点内处理导航、重命名和删除。
pub(crate) fn handle_folder_keys(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) -> bool {
    if !state.folder_has_focus || state.left_sidebar_collapsed { return false; }
    let keys = [Key::Down, Key::Up, Key::Right, Key::Left, Key::Enter, Key::F2, Key::Delete];
    let Some(key) = keys.into_iter().find(|key| ui.key_pressed(*key)) else { return false; };
    ui.take_key(key);
    let mut rows = Vec::new();
    append_visible(&state.folders, &state.expanded_folders, "", &mut rows);
    let index = visible_focus(state, &rows);
    if matches!(key, Key::Down | Key::Up) {
        if let Some(target) = adjacent(&rows, index, key) {
            actions.push(UiAction::Selection(SelectionAction::Folder {
                id: target.id.clone(), additive: ui.input().command, range: ui.input().shift,
            }));
        }
    } else if let Some(index) = index {
        let row = rows[index];
        let child = rows.get(index + 1).filter(|next| next.parent_id == row.id).copied();
        let has_children = state.folders.iter().any(|next| next.parent_id == row.id);
        let row = row.clone();
        apply_focused_key(state, actions, &row, child.map(|f| f.id.clone()), has_children, key);
    }
    true
}

/// 将折叠子目录的焦点定位到可见祖先。
fn visible_focus(state: &UiViewState, rows: &[&FolderItemView]) -> Option<usize> {
    let mut id = state.folder_focus_id.as_deref().or(state.selected_folder.as_deref())?;
    for _ in 0..state.folders.len() {
        if let Some(index) = rows.iter().position(|folder| folder.id == id) { return Some(index); }
        id = state.folders.iter().find(|folder| folder.id == id)?.parent_id.as_str();
    }
    None
}

/// 按当前展开状态收集可见目录。
fn append_visible<'a>(folders: &'a [FolderItemView], expanded: &BTreeSet<String>, parent: &str, out: &mut Vec<&'a FolderItemView>) {
    for folder in folders.iter().filter(|folder| folder.parent_id == parent) {
        out.push(folder);
        if expanded.contains(&folder.id) { append_visible(folders, expanded, &folder.id, out); }
    }
}

/// 取得相邻可见行，跨越边界时停留。
fn adjacent<'a>(rows: &[&'a FolderItemView], index: Option<usize>, key: Key) -> Option<&'a FolderItemView> {
    match (index, key) {
        (Some(i), Key::Down) => rows.get(i + 1).or_else(|| rows.get(i)).copied(),
        (Some(i), _) => rows.get(i.saturating_sub(1)).copied(),
        (None, Key::Down) => rows.first().copied(),
        (None, _) => rows.last().copied(),
    }
}

/// 分发焦点行操作并维持树的展开状态。
fn apply_focused_key(state: &mut UiViewState, actions: &mut Vec<UiAction>, row: &FolderItemView, child: Option<String>, has_children: bool, key: Key) {
    let open = state.expanded_folders.contains(&row.id);
    let target = match key {
        Key::Right if has_children && !open => { state.expanded_folders.insert(row.id.clone()); None }
        Key::Right => child,
        Key::Left if has_children && open => { state.expanded_folders.remove(&row.id); None }
        Key::Left if !row.parent_id.is_empty() => Some(row.parent_id.clone()),
        Key::Enter => Some(row.id.clone()),
        Key::F2 => {
            state.gov.folder_rename = Some((row.id.clone(), row.name.clone()));
            None
        }
        Key::Delete => {
            request_folder_delete(state, &row.id, actions);
            None
        }
        _ => None,
    };
    if let Some(id) = target { actions.push(UiAction::SelectFolder(Some(id))); }
}

/// 冻结焦点行或包含该行的已选集合。
pub(super) fn request_folder_delete(state: &UiViewState, id: &str, actions: &mut Vec<UiAction>) {
    let ids = if state.selected_folders.contains(id) && state.selected_folders.len() > 1 {
        state.folder_selection_order.clone()
    } else {
        vec![id.to_owned()]
    };
    actions.push(UiAction::Selection(SelectionAction::RequestDeleteFolders(ids)));
}

/// 焦点变更时滚动目标行进入侧栏视口。
pub(super) fn reveal_folder_focus(ui: &mut Ui<'_>, focused: Option<&(String, Response)>) {
    let previous = ui.local("folder-scroll-focus", || None::<String>);
    let id = focused.map(|(id, _)| id);
    if previous.as_ref() == id { return; }
    if let Some((_, row)) = focused { ui.scroll_into_view(row); }
    ui.local_mut("folder-scroll-focus", || None::<String>, |last| *last = id.cloned());
}
