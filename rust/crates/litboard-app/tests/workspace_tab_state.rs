//! 用合成库验证标签的浏览状态、固定顺序和撤销关闭。

use cpui::Sort;
use litboard_app::AppState;
use litboard_ui::{LibraryLocation, LibraryScope, TabDrop, UiAction, WorkspaceAction, WorkspaceTab, WorkspaceTabs};

/// 通过应用入口执行标签动作。
fn act(app: &mut AppState, action: WorkspaceAction) {
    app.dispatch(UiAction::Workspace(action));
}

/// 返回当前标签身份。
fn active(app: &AppState) -> WorkspaceTab {
    app.view.workspace.active().unwrap().clone()
}

/// 标签保留各自的条件、排序和多选。
#[test]
fn library_tabs_keep_filters_and_selection_after_split() {
    let mut app = AppState::with_synthetic_count(12);
    let first = active(&app);
    let paper = app.view.visible_papers[0].id.clone();
    app.view.exact_bibkeys.insert("example".into());
    app.view.selected_folders.insert("f_root".into());
    app.view.folder_selection_order.push("f_root".into());
    app.view.gov.checked_ids.insert(paper.clone());
    act(&mut app, WorkspaceAction::SortLibrary(Some(Sort::descending(1))));
    act(&mut app, WorkspaceAction::OpenLocation(LibraryLocation::Scope(LibraryScope::Recent)));
    let second = active(&app);
    act(&mut app, WorkspaceAction::Move { tab: second.clone(), pane: 0, drop: TabDrop::Right });
    assert_eq!(app.view.workspace.visible_libraries().len(), 2);
    app.dispatch(UiAction::SearchChanged("another tab".into()));
    act(&mut app, WorkspaceAction::Select(first));
    assert_eq!(app.view.table_sort, Some(Sort::descending(1)));
    assert!(app.view.exact_bibkeys.contains("example"));
    assert!(app.view.selected_folders.contains("f_root"));
    assert!(app.view.gov.checked_ids.contains(&paper));
    act(&mut app, WorkspaceAction::Select(second));
    assert_eq!(app.view.scope, LibraryScope::Recent);
    assert_eq!(app.view.search_query, "another tab");
    assert!(app.view.gov.checked_ids.is_empty());
}

/// 固定位置可持久化，关闭全部后可恢复标签。
#[test]
fn empty_workspace_reopens_the_last_pinned_tab() {
    let mut app = AppState::with_synthetic_count(4);
    let initial = active(&app);
    assert!(!app.view.workspace.is_pinned(&initial));
    app.view.expanded_folders.insert("f_storage".into());
    act(&mut app, WorkspaceAction::NewLibrary);
    let second = active(&app);
    act(&mut app, WorkspaceAction::TogglePinned(second.clone()));
    act(&mut app, WorkspaceAction::Move { tab: second.clone(), pane: 0, drop: TabDrop::Insert(0) });
    let snapshot = serde_json::to_value(app.view.workspace.snapshot()).unwrap();
    let restored = WorkspaceTabs::restore(serde_json::from_value(snapshot).unwrap());
    assert_eq!(restored.focused_tabs(), &[second.clone(), initial.clone()]);
    assert!(!restored.is_pinned(&initial));
    assert!(restored.is_pinned(&second));
    act(&mut app, WorkspaceAction::Close(initial));
    act(&mut app, WorkspaceAction::Close(second.clone()));
    assert!(app.view.workspace.active().is_none());
    assert_eq!(app.view.mounted_library(), None);
    assert!(app.view.expanded_folders.contains("f_storage"));
    act(&mut app, WorkspaceAction::ReopenClosed);
    assert_eq!(active(&app), second);
    assert!(app.view.workspace.is_pinned(&second));
}
