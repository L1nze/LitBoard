//! 回归测试：回收站删空后切文件夹正常显示文献、文件夹拖动排序/嵌套/防环/移回根级持久化。

use litboard_app::AppState;
use litboard_ui::{FolderDropMode, LibraryScope, UiAction};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn selecting_folder_after_purging_trash_resets_scope_and_shows_active_papers() {
    let mut state = AppState::with_synthetic_count(12);
    let pid = state.view.visible_papers[0].id.clone();
    state.dispatch(UiAction::ConfirmDeletePaper(pid.clone()));
    state.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    assert_eq!(state.view.visible_papers.len(), 1);
    state.dispatch(UiAction::PurgePaper(pid));
    assert_eq!(state.view.visible_papers.len(), 0);
    assert_eq!(state.view.stats.trash_count, 0);

    let root_folder = state.view.folders.iter().find(|f| f.count > 0).expect("active folder").id.clone();
    let expected_count = state.view.folders.iter().find(|f| f.id == root_folder).unwrap().count;
    state.dispatch(UiAction::SelectFolder(Some(root_folder)));
    assert_eq!(state.view.scope, LibraryScope::All);
    assert_eq!(state.view.visible_papers.len(), expected_count);

    state.dispatch(UiAction::SelectScope(LibraryScope::Unfiled));
    let other_folder = state.view.folders[0].id.clone();
    state.dispatch(UiAction::SelectFolder(Some(other_folder)));
    assert_eq!(state.view.scope, LibraryScope::All);
    assert!(!state.view.visible_papers.is_empty());
}

#[test]
fn folder_drag_reorder_nest_cycle_guard_and_root_move_persist_in_sqlite() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-folder-drag-{stamp}"));
    let mut state = AppState::open_library(&dir, &dir).expect("open");
    state.dispatch(UiAction::CreateFolder { name: "Alpha".into(), parent_id: String::new() });
    state.dispatch(UiAction::CreateFolder { name: "Beta".into(), parent_id: String::new() });
    state.dispatch(UiAction::CreateFolder { name: "Gamma".into(), parent_id: String::new() });
    let id_of = |s: &AppState, n: &str| s.view.folders.iter().find(|f| f.name == n).unwrap().id.clone();
    let (a, b, g) = (id_of(&state, "Alpha"), id_of(&state, "Beta"), id_of(&state, "Gamma"));

    // 1. 将 Gamma 拖到 Alpha 上方（Before）
    state.dispatch(UiAction::MoveFolder { source_id: g.clone(), target_id: Some(a.clone()), mode: FolderDropMode::Before });
    let names: Vec<&str> = state.view.folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, vec!["Gamma", "Alpha", "Beta"]);

    // 2. 将 Beta 拖入 Alpha 成为子目录（Inside）
    state.dispatch(UiAction::MoveFolder { source_id: b.clone(), target_id: Some(a.clone()), mode: FolderDropMode::Inside });
    assert_eq!(state.view.folders.iter().find(|f| f.id == b).unwrap().parent_id, a);

    // 3. 尝试将父目录 Alpha 拖入子目录 Beta（防循环嵌套拒绝）
    let fx = state.dispatch(UiAction::MoveFolder { source_id: a.clone(), target_id: Some(b.clone()), mode: FolderDropMode::Inside });
    assert!(fx.toast.as_deref().is_some_and(|t| t.contains("不能")));
    assert_eq!(state.view.folders.iter().find(|f| f.id == a).unwrap().parent_id, "");

    // 4. 将 Beta 移回根目录末尾（RootEnd）并重启 SQLite 校验持久顺序
    state.dispatch(UiAction::MoveFolder { source_id: b.clone(), target_id: None, mode: FolderDropMode::RootEnd });
    drop(state);
    let reopened = AppState::open_library(&dir, &dir).expect("reopen");
    let reopened_names: Vec<&str> = reopened.view.folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(reopened_names, vec!["Gamma", "Alpha", "Beta"]);
    drop(reopened);
    let _ = fs::remove_dir_all(&dir);
}
