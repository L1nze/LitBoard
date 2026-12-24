//! 隔离启动、手动恢复、旧定位与搬移回归。

use litboard_app::data_bootstrap::{LOCATOR_FILE, finish_locator_tasks, open_confirmed_library,
    resolve_startup_data_paths_checked, restore_selected, write_locator_file};
use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_ui::{SettingsAction, UiAction};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// 只启动内置 MCP，所有默认路径均指向临时目录。
fn mcp(root: &Path, env: &Path, args: &[&str]) -> bool {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_litboard-app"));
    cmd.env("APPDATA", root).env("XDG_CONFIG_HOME", root).env("LITBOARD_DATA_DIR", env);
    #[cfg(target_os = "macos")]
    cmd.env("HOME", root);
    cmd.arg("--mcp").args(args).stdin(Stdio::null()).output().unwrap().status.success()
}

/// 显式文件绕过损坏定位，旧参数读取自己的定位文件。
#[test]
fn mcp_explicit_priority_and_legacy_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let lib = root.join("试验库");
    let user = root.join("旧用户");
    let absent = root.join("absent");
    drop(WorkspaceService::open(&lib, &lib).unwrap());
    fs::create_dir(&user).unwrap();
    write_locator_file(&user, &user, &lib).unwrap();
    assert!(mcp(root, &lib, &[]));
    assert!(mcp(root, &absent, &[&format!("--user-data-dir={}", user.display())]));
    assert!(mcp(root, &absent, &[&format!("--data-dir={}", lib.display())]));
    assert!(!mcp(root, &lib, &["--data-dir="]));
    fs::write(user.join(LOCATOR_FILE), "{").unwrap();
    assert!(!mcp(root, &lib, &["--user-data-dir", user.to_str().unwrap()]));
    assert!(mcp(root, &absent, &["--user-data-dir", user.to_str().unwrap(),
        &format!("--db={}", lib.join("litboard.sqlite").display())]));
    assert!(!absent.exists());
}

/// 仅允许手动选择的有效备份恢复，坏清单不妨碍旧项。
#[test]
fn damaged_library_preserves_original_and_skips_invalid_snapshots() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path().join("lib");
    let backup = tmp.path().join("backup");
    let svc = WorkspaceService::open(&lib, &lib).unwrap();
    svc.create_backup(&backup, 3).unwrap();
    litboard_sync::save_sync_base(&lib, svc.workspace()).unwrap();
    drop(svc);
    let bad = backup.join("snapshots/zz-invalid");
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("manifest.json"), "{").unwrap();
    assert!(litboard_assets::list_snapshots(&backup).is_err());
    let db = lib.join("litboard.sqlite");
    fs::write(&db, b"corrupt").unwrap();
    let paths = resolve_startup_data_paths_checked(&lib).unwrap();
    assert!(open_confirmed_library(&lib, &lib, None).is_err());
    assert!(restore_selected(&lib, &lib, &bad).is_err());
    assert_eq!(fs::read(&db).unwrap(), b"corrupt");
    assert!(!litboard_sync::ledger_store::load_sync_state(&lib).unwrap().restored);
    restore_selected(&lib, &lib, &backup).unwrap();
    assert!(litboard_sync::ledger_store::load_sync_state(&lib).unwrap().restored);
    assert!(restore_selected(&lib, &lib, &backup).is_err());
    drop(open_confirmed_library(&paths.config_dir, &paths.library_dir, None).unwrap());
    assert!(fs::read_dir(&lib).unwrap().flatten().any(|entry| entry.file_name().to_string_lossy()
        .starts_with("litboard.sqlite.corrupt-") && fs::read(entry.path()).unwrap() == b"corrupt"));
}

/// 有歧义的搬移保留原定位和旧备份，缺失原库时停止。
#[test]
fn pending_locator_keeps_unverified_source() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let target = root.join("目标");
    let locator = root.join(LOCATOR_FILE);
    let raw = json!({"pending":{"configDir":target,"libraryDir":target},"pendingCleanup":{},"runtimeSweep":{}});
    fs::write(&locator, raw.to_string()).unwrap();
    assert!(resolve_startup_data_paths_checked(root).is_err());
    drop(WorkspaceService::open(root, root).unwrap());
    let paths = resolve_startup_data_paths_checked(root).unwrap();
    assert!(finish_locator_tasks(&paths).unwrap().unwrap().contains("手动合并"));
    assert_eq!(fs::read_to_string(locator).unwrap(), raw.to_string());
    assert!(!target.exists());
}

/// 缺失或冲突的目标副本不能重写旧引用。
#[test]
fn verified_legacy_rebase_keeps_original_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let from = root.join("from");
    let to = root.join("to");
    let mut svc = WorkspaceService::open(&to, &to).unwrap();
    for dir in [&from, &to] { fs::create_dir_all(dir.join("attachments")).unwrap(); }
    let src = from.join("attachments/sample.pdf");
    let dst = to.join("attachments/sample.pdf");
    fs::write(&src, b"same").unwrap();
    fs::write(&dst, b"other").unwrap();
    let ws = serde_json::from_value(json!({"papers":[{"id":"p1", "title":"Paper", "pdfPath":src}]})).unwrap();
    svc.replace_all(ws).unwrap();
    drop(svc);
    let raw = json!({"configDir":to, "libraryDir":to, "pendingRebase":{"fromConfigDir":from,"toConfigDir":to}});
    fs::write(root.join(LOCATOR_FILE), raw.to_string()).unwrap();
    let paths = resolve_startup_data_paths_checked(root).unwrap();
    assert!(finish_locator_tasks(&paths).is_err());
    fs::write(&dst, b"same").unwrap();
    assert!(finish_locator_tasks(&paths).unwrap().is_none());
    let svc = WorkspaceService::open(&to, &to).unwrap();
    assert_eq!(Path::new(&svc.workspace().papers[0].pdf_path), dst);
    assert!(src.exists());
}

/// 台账含未检查点 WAL 时仍复制最近的有效记录。
#[test]
fn relocation_preserves_history_and_attempts() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("old");
    let new = tmp.path().join("new");
    let mut app = AppState::open_library(&old, &old).unwrap();
    let ledger = rusqlite::Connection::open(old.join("enrich-attempts.sqlite")).unwrap();
    ledger.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE attempts(id TEXT PRIMARY KEY, at INTEGER, baseline TEXT); INSERT INTO attempts VALUES ('id',1,'hash');").unwrap();
    let name = "litboard.sqlite.pre-v7.bak";
    fs::write(old.join(name), b"backup").unwrap();
    app.apply_picked_settings_path("data", &new);
    app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    assert_eq!(fs::read(new.join(name)).unwrap(), b"backup");
    assert_eq!(fs::read(old.join(name)).unwrap(), b"backup");
    let copy = rusqlite::Connection::open(new.join("enrich-attempts.sqlite")).unwrap();
    assert_eq!(copy.query_row("SELECT baseline FROM attempts", [], |r| r.get::<_, String>(0)).unwrap(), "hash");
    let other = tmp.path().join("other");
    drop(AppState::open_library(&other, &other).unwrap());
    assert!(!other.join("enrich-attempts.sqlite").exists());
}
