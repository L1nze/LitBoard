//! 用临时库验证详情折叠在各窗口之间独立保存。

use super::*;
use cpui::App;
use std::collections::BTreeSet;

/// 新窗继承父窗折叠，各窗修改和恢复互不覆盖。
#[test]
fn folded_detail_sections_restore_per_window() {
    let root = tempfile::tempdir().unwrap();
    let mut app = start(root.path());
    assert_sections(&app, &[]);
    toggle(&mut app, "abstract");
    let (child, native) = app.register_workspace_window(app.fresh_window_view());
    app.mount_workspace_window(child);
    assert_sections(&app, &["abstract"]);
    toggle(&mut app, "abstract");
    toggle(&mut app, "notes");
    app.mount_workspace_window(0);
    assert_sections(&app, &["abstract"]);
    assert!(app.request_workspace_quit().should_quit);
    drop(app);
    let mut app = start(root.path());
    assert_sections(&app, &["abstract"]);
    app.mount_workspace_window(child);
    assert_sections(&app, &["notes"]);
    assert!(app.close_requested(Window::MAIN));
    app.archive_closed_windows(&[native]);
    drop(app);
    assert_sections(&start(root.path()), &["notes"]);
}

/// 重启时不以旧工作区布局覆盖刚保存的折叠。
#[test]
fn fresh_main_section_settings_win_over_stale_workspace() {
    let root = tempfile::tempdir().unwrap();
    let mut app = start(root.path());
    toggle(&mut app, "tags");
    app.persist_workspace_session().unwrap();
    toggle(&mut app, "tags");
    toggle(&mut app, "attachments");
    drop(app);
    assert_sections(&start(root.path()), &["attachments"]);
}

/// 从正常工作区入口读取隔离测试库。
fn start(root: &Path) -> LitBoardApp {
    let mut app = LitBoardApp::open_library(root, root).unwrap();
    app.enable_workspace_session();
    app
}

/// 使用真实详情折叠动作修改当前窗口。
fn toggle(app: &mut LitBoardApp, key: &str) {
    let fx = app.state.dispatch(UiAction::ToggleDetailSection(key.into()));
    assert!(fx.toast.is_none(), "{:?}", fx.toast);
}

/// 核对当前窗的所有已折叠分组。
fn assert_sections(app: &LitBoardApp, expected: &[&str]) {
    let expected: BTreeSet<_> = expected.iter().map(|key| (*key).to_owned()).collect();
    assert_eq!(app.state.view.collapsed_detail_sections, expected);
}
