//! 启动定位文件与会话根目录的隔离回归。

use litboard_app::AppState;
use litboard_app::app_settings::{AppSettings, load_settings, save_settings_atomic};
use litboard_app::data_bootstrap::{LOCATOR_FILE, resolve_startup_data_paths_checked};
use litboard_library::WorkspaceService;
use litboard_ui::{SettingsAction, UiAction};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

/// 缺失定位文件、旧版可选字段和未创建的绝对目录仍可正常解析。
#[test]
fn locator_accepts_initial_and_legacy_paths() {
    let root = tempfile::tempdir().unwrap();
    let bootstrap = root.path().join("bootstrap");
    let paths = resolve_startup_data_paths_checked(&bootstrap).unwrap();
    assert_eq!(paths.config_dir, bootstrap);
    assert_eq!(paths.library_dir, bootstrap);
    assert!(!bootstrap.exists());
    fs::create_dir(&bootstrap).unwrap();
    let library = root.path().join("future-library");
    fs::write(bootstrap.join(LOCATOR_FILE), json!({
        "version": 1, "configDir": "", "libraryDir": library, "backupDir": null, "legacyField": true
    }).to_string()).unwrap();
    let paths = resolve_startup_data_paths_checked(&bootstrap).unwrap();
    assert_eq!(paths.config_dir, bootstrap);
    assert_eq!(paths.library_dir, library);
    assert!(!library.exists());
}

/// 拒绝类型错误、非对象、重复字段和相对目录，保留原定位文件。
#[test]
fn locator_rejects_invalid_existing_documents() {
    let root = tempfile::tempdir().unwrap();
    let locator = root.path().join(LOCATOR_FILE);
    for invalid in ["{broken", "[]", "null", r#"{"libraryDir":42}"#, r#"{"libraryDir":"relative"}"#,
        r#"{"configDir":"","configDir":""}"#] {
        fs::write(&locator, invalid).unwrap();
        let err = resolve_startup_data_paths_checked(root.path()).unwrap_err();
        assert!(err.contains(LOCATOR_FILE), "{err}");
        assert_eq!(fs::read_to_string(&locator).unwrap(), invalid);
    }
    assert!(!root.path().join("litboard.sqlite").exists());
}

/// 在临时默认目录运行独立 MCP 进程，禁止读取真实默认目录。
fn run_mcp(default_parent: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_litboard-app"));
    cmd.env_remove("LITBOARD_DATA_DIR").env("APPDATA", default_parent).env("XDG_CONFIG_HOME", default_parent);
    #[cfg(target_os = "macos")]
    cmd.env("HOME", default_parent);
    cmd.arg("--mcp").args(args).stdin(Stdio::null()).output().unwrap()
}

/// 返回 MCP 进程的隔离默认引导目录。
fn default_bootstrap(parent: &Path) -> std::path::PathBuf {
    #[cfg(target_os = "macos")]
    let parent = parent.join("Library/Application Support");
    parent.join("litboard")
}

/// 默认目录已有可用数据库时，损坏定位文件仍必须造成启动失败。
#[test]
fn mcp_rejects_corrupt_locator_and_respects_explicit_overrides() {
    let root = tempfile::tempdir().unwrap();
    let bootstrap = default_bootstrap(root.path());
    let explicit = root.path().join("explicit");
    let missing = root.path().join("missing");
    drop(WorkspaceService::open(&bootstrap, &bootstrap).unwrap());
    drop(WorkspaceService::open(&explicit, &explicit).unwrap());
    let locator = bootstrap.join(LOCATOR_FILE);
    fs::write(&locator, "{broken").unwrap();
    let output = run_mcp(root.path(), &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains(LOCATOR_FILE));
    assert_eq!(fs::read_to_string(&locator).unwrap(), "{broken");
    let library = explicit.to_str().unwrap();
    let absent = missing.to_str().unwrap();
    let db = explicit.join("litboard.sqlite");
    for args in [vec!["--data-dir", library, "--library-dir", absent], vec!["--library-dir", library],
        vec!["--config-dir", library], vec!["--config-dir", absent, "--library-dir", library],
        vec!["--db", db.to_str().unwrap(), "--data-dir", absent]] {
        let output = run_mcp(root.path(), &args);
        assert!(output.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&output.stderr));
    }
    assert!(!missing.exists());
}

/// 手输的缓存路径及其下级目录必须在设置落盘和会话切换前拒绝。
#[test]
fn session_root_rejects_manually_entered_cache_paths() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let mut app = AppState::open_library(&data, &data).unwrap();
    let original = app.settings.agent_session_root.clone();
    let current = app.view.agent.active_session_id.clone();
    for name in [".ai_cache", ".AI-CACHE"] {
        let cache = root.path().join(name);
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join("marker"), b"external").unwrap();
        for selected in [cache.clone(), cache.join("nested/session")] {
            app.view.settings.agent_session_root = selected.to_string_lossy().into_owned();
            app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
            assert!(app.view.settings.save_status.contains("LitMCP"));
            assert_eq!(app.settings.agent_session_root, original);
            assert_eq!(app.view.settings.agent_session_root, original);
            assert_eq!(load_settings(&data, &data).agent_session_root, original);
            assert_eq!(app.view.agent.active_session_id, current);
            assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
            assert_eq!(fs::read(cache.join("marker")).unwrap(), b"external");
        }
    }
}

/// 旧设置已含受保护目录时，启动只在工作区默认会话目录创建会话。
#[test]
fn session_root_from_old_settings_cannot_write_into_cache() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let cache = root.path().join(".AI-CACHE");
    fs::create_dir_all(&data).unwrap();
    fs::create_dir(&cache).unwrap();
    let settings = AppSettings { agent_session_root: cache.join("nested").to_string_lossy().into_owned(), ..Default::default() };
    save_settings_atomic(&data, &settings).unwrap();
    let app = AppState::open_library(&data, &data).unwrap();
    assert!(app.view.settings.save_status.contains("LitMCP"));
    assert!(app.view.agent.active_session_id.is_some());
    assert!(data.join("会话记录/index.json").is_file());
    assert_eq!(fs::read_dir(cache).unwrap().count(), 0);
}
