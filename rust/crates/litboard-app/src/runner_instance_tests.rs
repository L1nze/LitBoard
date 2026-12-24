//! 隔离进程验证搬库期间的互斥、定位文件回滚和次实例消息归属。

use super::{DesktopInstance, LitBoardApp};
use crate::data_bootstrap::{LOCATOR_FILE, resolve_startup_data_paths_checked, write_locator_file};
use litboard_ui::{SettingsAction, UiAction};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 生成与桌面相同的隔离实例路径。
fn directory(root: &Path, lib: &Path) -> PathBuf {
    let paths = resolve_startup_data_paths_checked(lib).unwrap();
    root.join("runtime").join(DesktopInstance::domain(Some(&paths)).unwrap())
}

/// 启动持有原库锁的真实桌面状态。
fn open(root: &Path) -> LitBoardApp {
    let old = root.join("旧库");
    let bootstrap = root.join("bootstrap");
    write_locator_file(&bootstrap, &old, &old).unwrap();
    let instance = DesktopInstance::start(directory(root, &old), &[]).unwrap().unwrap();
    let app = LitBoardApp::open_library_with_bootstrap(&old, &old, Some(&bootstrap)).unwrap();
    app.with_desktop_instance(instance)
}

/// 经设置动作搬移，检查实际连接与选择框一致。
fn relocate(app: &mut LitBoardApp, target: &Path) -> bool {
    app.state.wait_for_background_jobs(Duration::from_secs(3));
    app.state.apply_picked_settings_path("data", target);
    app.state.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    let actual = app.state.library_dir.as_deref().unwrap();
    assert_eq!(actual, Path::new(&app.state.view.settings.library_dir));
    actual == target
}

/// 新进程只争取锁，不打开或写入文献。
#[test]
#[ignore = "由搬库回归在独立子进程中启动"]
fn secondary() {
    let dir = PathBuf::from(std::env::var_os("LITBOARD_TEST_MOVE_LOCK").unwrap());
    let label = std::env::var("LITBOARD_TEST_MOVE_LABEL").unwrap();
    let owner = DesktopInstance::start(dir, std::slice::from_ref(&label)).unwrap();
    assert_eq!(owner.is_some(), label == "primary");
}

/// 用真实子进程验证占用状态及参数转交。
fn check(root: &Path, lib: &Path, label: &str) {
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "runner::instance_tests::secondary"])
        .env("LITBOARD_TEST_MOVE_LOCK", directory(root, lib))
        .env("LITBOARD_TEST_MOVE_LABEL", label)
        .output().unwrap();
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success() && output.contains("1 passed"), "{output}");
}

/// 接收当前库唯一预期的转交参数。
fn expect_message(app: &LitBoardApp, label: &str) {
    let instance = app.state.housekeeping.instance.as_ref().unwrap();
    let msg = instance.messages.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(msg.args, [label]);
}

/// 连续搬移不串库，原目录和退出后的新库可重开。
#[test]
fn two_moves_replace_locks_and_inboxes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut app = open(root);
    let mut from = root.join("旧库");
    for label in ["第二个库", "第三个库"] {
        check(root, &from, "old-pending");
        let to = root.join(label);
        assert!(relocate(&mut app, &to), "{}", app.state.view.settings.data_path_status);
        let paths = resolve_startup_data_paths_checked(&root.join("bootstrap")).unwrap();
        assert_eq!(paths.library_dir, to);
        check(root, &from, "primary");
        check(root, &to, label);
        expect_message(&app, label);
        from = to;
    }
    drop(app);
    check(root, &from, "primary");
}

/// 另一窗口已预占空目录时拒绝搬移且不转发。
#[test]
fn occupied_destination_does_not_receive_move_or_data() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut app = open(root);
    let to = root.join("已占用");
    let other = DesktopInstance::start(directory(root, &to), &[]).unwrap().unwrap();
    assert!(!relocate(&mut app, &to));
    assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0);
    check(root, &root.join("旧库"), "unchanged");
    expect_message(&app, "unchanged");
    check(root, &to, "other");
    let msg = other.messages.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(msg.args, ["other"]);
    drop(other);
    assert!(relocate(&mut app, &to));
}

/// 目标已复制但定位发布受阻时只回收预占。
#[test]
fn failed_locator_publication_keeps_original_guard() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut app = open(root);
    let to = root.join("待迁入");
    let locator = root.join("bootstrap").join(LOCATOR_FILE);
    std::fs::write(&locator, b"{broken").unwrap();
    assert!(!relocate(&mut app, &to));
    assert_eq!(std::fs::read(&locator).unwrap(), b"{broken");
    assert!(!to.join("litboard.sqlite").exists());
    check(root, &to, "primary");
    check(root, &root.join("旧库"), "original");
    expect_message(&app, "original");
}
