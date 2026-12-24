//! 用临时库和离屏窗口验证启动恢复与旧记录迁移。

use super::*;
use cpui::{App, Context, Offscreen};
use litboard_ui::{LibraryLocation, LibraryScope, TabDrop, WorkspaceTabs};

/// 空库先恢复普通库标签，也能恢复主动关闭的空布局。
#[test]
fn empty_library_keeps_saved_tab_or_welcome_page() {
    let root = tempfile::tempdir().unwrap();
    let mut app = start(root.path());
    let tab = app.state.view.workspace.active().cloned().unwrap();
    let WorkspaceTab::Library(id) = tab else { panic!("首次启动应打开文献库") };
    assert_eq!(app.state.view.library_location(id), LibraryLocation::Scope(LibraryScope::All));
    assert!(!app.state.view.workspace.is_pinned(&tab));
    assert!(app.close_requested(Window::MAIN));
    drop(app);
    let mut app = start(root.path());
    assert_eq!(app.state.view.workspace.all_tabs(), [tab]);
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::CloseFocused));
    assert!(app.close_requested(Window::MAIN));
    drop(app);
    let mut reopened = start(root.path());
    assert!(reopened.state.view.workspace.active().is_none());
    assert!(reopened.state.view.workspace.all_tabs().is_empty());
    assert!(reopened.state.view.mounted_library().is_none());
    litboard_ui::install_translations();
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut target = Offscreen::new(1280., 800., 1.).unwrap();
    for _ in 0..2 { ctx.frame(&mut target, &mut reopened); }
    assert!(ctx.accessibility().nodes.iter().any(|(_, node)| node.label() == Some("导入文件夹") || node.value() == Some("导入文件夹")));
}

/// 恢复退出前的分栏、分组顺序和手工固定。
#[test]
fn split_tabs_keep_order_focus_and_manual_pins_after_quit() {
    let root = tempfile::tempdir().unwrap();
    let mut app = start(root.path());
    let first = app.state.view.workspace.active().cloned().unwrap();
    let second = new_library(&mut app);
    let third = new_library(&mut app);
    let tabs = &mut app.state.view.workspace;
    tabs.move_tab(&third, 0, TabDrop::Right);
    tabs.set_pinned(&second, true);
    let visible = tabs.visible_libraries();
    let order = tabs.all_tabs();
    assert!(app.request_workspace_quit().should_quit);
    drop(app);
    let mut reopened = start(root.path());
    let tabs = &mut reopened.state.view.workspace;
    assert_eq!(tabs.all_tabs(), order);
    assert_eq!(tabs.visible_libraries(), visible);
    assert_eq!(tabs.active(), Some(&third));
    assert_eq!(tabs.siblings(&first).0, [second.clone(), first.clone()]);
    assert!(tabs.is_pinned(&second));
    assert!(!tabs.is_pinned(&first) && !tabs.is_pinned(&third));
    tabs.set_pinned(&second, false);
    assert!(reopened.close_requested(Window::MAIN));
    drop(reopened);
    assert!(!start(root.path()).state.view.workspace.is_pinned(&second));
}

/// 旧默认固定一次迁移，新手工固定正常保存。
#[test]
fn legacy_initial_pin_is_unset_without_removing_other_pins() {
    let root = tempfile::tempdir().unwrap();
    let mut app = start(root.path());
    let initial = WorkspaceTab::Library(1);
    app.state.view.mount_library(None);
    app.state.view.workspace = WorkspaceTabs::default();
    app.state.view.workspace.open(initial.clone());
    app.state.view.mount_library(Some(1));
    let other = new_library(&mut app);
    app.state.view.workspace.set_pinned(&initial, true);
    app.state.view.workspace.set_pinned(&other, true);
    assert!(app.close_requested(Window::MAIN));
    drop(app);
    write_legacy_version(root.path());
    let mut restored = start(root.path());
    assert!(!restored.state.view.workspace.is_pinned(&initial));
    assert!(restored.state.view.workspace.is_pinned(&other));
    restored.state.dispatch(UiAction::Workspace(WorkspaceAction::TogglePinned(initial.clone())));
    assert!(restored.close_requested(Window::MAIN));
    drop(restored);
    assert!(start(root.path()).state.view.workspace.is_pinned(&initial));
}

/// 启动链接使用阅读器原属窗口并保留其标签。
#[test]
fn startup_link_opens_restored_reader_in_its_original_window() {
    let root = tempfile::tempdir().unwrap();
    seed_library(root.path(), true);
    let mut app = start(root.path());
    let initial = app.state.view.workspace.active().cloned().unwrap();
    let (child, _) = app.register_workspace_window(app.fresh_window_view());
    app.mount_workspace_window(child);
    let library = app.state.view.workspace.active().cloned().unwrap();
    let reader_id = open_pdf(&mut app);
    let reader = WorkspaceTab::Reader(reader_id.clone());
    app.state.view.workspace.set_pinned(&reader, true);
    app.state.focus_workspace_tab(&library);
    app.mount_workspace_window(0);
    assert!(app.request_workspace_quit().should_quit);
    drop(app);
    let mut reopened = start(root.path());
    let args = ["LitBoard".into(), "litboard://open/paper/paper?attachment=pdf&page=2".into()];
    reopened.apply_startup_links(&args);
    assert_eq!(reopened.state.view.workspace.all_tabs(), [initial]);
    reopened.mount_workspace_window(child);
    assert_eq!(reopened.state.view.workspace.active(), Some(&reader));
    assert_eq!(reopened.state.view.workspace.all_tabs(), [reader.clone(), library]);
    assert!(reopened.state.view.workspace.is_pinned(&reader));
    assert_eq!(reopened.state.view.reader_tabs.iter().find(|tab| tab.id == reader_id).unwrap().page_index, 1);
}

/// 从已移除附件的独立阅读窗恢复为空布局。
#[test]
fn invalid_last_reader_does_not_create_default_tab() {
    let root = tempfile::tempdir().unwrap();
    let pdf = seed_library(root.path(), true);
    let mut app = start(root.path());
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::CloseFocused));
    open_pdf(&mut app);
    assert!(app.close_requested(Window::MAIN));
    drop(app);
    std::fs::write(pdf, b"invalid replacement").unwrap();
    let reopened = start(root.path());
    assert!(reopened.state.view.reader_tabs.is_empty());
    assert!(reopened.state.view.workspace.all_tabs().is_empty());
}

/// 使用正常会话恢复入口打开隔离文献库。
fn start(root: &Path) -> LitBoardApp {
    let mut app = LitBoardApp::open_library(root, root).unwrap();
    app.enable_workspace_session();
    app
}

/// 通过正常动作创建普通库标签。
fn new_library(app: &mut LitBoardApp) -> WorkspaceTab {
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::NewLibrary));
    app.state.view.workspace.active().cloned().unwrap()
}

/// 把测试工作区标记为早期版本。
fn write_legacy_version(root: &Path) {
    let file = root.join("workspace-session.json");
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    json["version"] = 1.into();
    std::fs::write(file, serde_json::to_vec(&json).unwrap()).unwrap();
}
