//! 启动路径发现、Electron 配置/DPAPI 迁移、调研库定位与自动维护端到端测试。

#![forbid(unsafe_code)]

use cpui::{App, Window};
use litboard_app::app_settings::{AppSettings, save_settings_atomic};
use litboard_app::cred_vault::{
    CRED_OPENALEX, CRED_S2, CRED_WEBDAV_PASS, cred_ai_provider_key,
};
use litboard_app::data_bootstrap::{resolve_startup_data_paths, write_locator_file};
use litboard_app::{AppState, LitBoardApp};
use litboard_assets::list_snapshots;
use litboard_library::WorkspaceService;
use litboard_research::{ResearchDb, ResearchWork, WorkQuery};
use litboard_ui::{EditPaperDraft, UiAction};
use rusqlite::Connection;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时根目录（绝不触碰真实用户目录）。
fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("litboard-boot-{tag}-{}-{stamp}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir temp root");
    dir
}

/// 在指定文献库目录写入一篇测试文献并提交落盘。
fn seed_library_paper(cfg_dir: &Path, lib_dir: &Path, title: &str) {
    let mut svc = WorkspaceService::open(cfg_dir, lib_dir).expect("open seed library");
    svc.import_bibtex_text(&format!(
        "@article{{seed2025, title={{{title}}}, author={{Lin, Ze}}, year={{2025}}, doi={{10.1000/seed}}}}"
    ));
    svc.save_incremental().expect("save seed library");
}

/// 在 Windows 上使用真实 CurrentUser DPAPI 加密明文为 Base64。
#[cfg(windows)]
fn dpapi_encrypt_b64(plain: &str) -> String {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const PS: &str = concat!(
        "[Console]::InputEncoding=[Text.Encoding]::UTF8;",
        "Add-Type -AssemblyName System.Security;",
        "$t=[Console]::In.ReadToEnd();",
        "$b=[Text.Encoding]::UTF8.GetBytes($t);",
        "$e=[Security.Cryptography.ProtectedData]::Protect($b,$null,'CurrentUser');",
        "[Convert]::ToBase64String($e)"
    );
    let mut child = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", PS])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW).spawn().expect("spawn powershell");
    child.stdin.take().expect("stdin").write_all(plain.as_bytes()).expect("write stdin");
    let out = child.wait_with_output().expect("wait ps");
    assert!(out.status.success(), "dpapi protect failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// 非 Windows 环境占位返回伪密文。
#[cfg(not(windows))]
fn dpapi_encrypt_b64(plain: &str) -> String {
    plain.to_owned()
}

/// 校验首次 `.pre-rust.bak` 备份与 `configDir/research/research.db` 读取。
fn assert_pre_rust_and_research(state: &AppState, lib_dir: &Path) {
    let pre_bak = lib_dir.join("litboard.sqlite.pre-rust.bak");
    assert!(pre_bak.is_file(), "pre-rust backup must be created once");
    let bak_conn = Connection::open(&pre_bak).expect("open pre-rust bak");
    let bak_count: i64 = bak_conn.query_row("SELECT COUNT(*) FROM papers", [], |r| r.get(0)).expect("count");
    assert_eq!(bak_count, 1);
    let works = state.research_db.as_ref().expect("research db")
        .with_db(|d| d.query_works(&WorkQuery { limit: 10, ..Default::default() })).expect("query works");
    assert!(works.works.iter().any(|w| w.id == "W_CFG_REAL"), "must retain the previous research library");
}

/// 验证分离目录 `data-paths.json`、`configDir/research.db` 与 `.pre-rust.bak` 创建。
#[test]
fn locator_separated_dirs_research_db_and_pre_rust_backup() {
    let root = temp_root("locator");
    let (default_dir, cfg_dir, lib_dir, bak_dir) = (root.join("def"), root.join("cfg"), root.join("lib"), root.join("bak"));
    for d in [&default_dir, &cfg_dir, &lib_dir, &bak_dir] { fs::create_dir_all(d).expect("mkdir"); }
    seed_library_paper(&cfg_dir, &lib_dir, "Pre-Rust Formal Paper");
    let mut rdb = ResearchDb::open(&cfg_dir.join("research")).expect("open cfg research");
    rdb.upsert_works(&[ResearchWork { id: "W_CFG_REAL".into(), title: "Config Dir Research Work".into(), year: Some(2025), ..ResearchWork::default() }]).expect("seed");
    drop(rdb);
    fs::write(default_dir.join("data-paths.json"), serde_json::to_string_pretty(&json!({
        "version": 1, "configDir": cfg_dir, "libraryDir": lib_dir, "backupDir": bak_dir, "backupKeep": 5, "customField": "keep-me"
    })).expect("json")).expect("write locator");
    let paths = resolve_startup_data_paths(&default_dir);
    assert_eq!((&paths.config_dir, &paths.library_dir, paths.legacy_backup_dir.as_ref()), (&cfg_dir, &lib_dir, Some(&bak_dir)));
    let state = AppState::open_library_with_bootstrap(&paths.config_dir, &paths.library_dir, Some(&paths.bootstrap_dir)).expect("open");
    assert_eq!(state.view.visible_papers[0].title, "Pre-Rust Formal Paper");
    assert_pre_rust_and_research(&state, &lib_dir);
    assert!(lib_dir.join("research.db").is_file());
    assert!(cfg_dir.join("research/research.db").is_file());
    assert!(!cfg_dir.join("research.db").exists());
    drop(state);
    write_locator_file(&default_dir, &root.join("next-cfg"), &lib_dir).expect("write locator");
    let raw: serde_json::Value = serde_json::from_str(&fs::read_to_string(default_dir.join("data-paths.json")).expect("read")).expect("parse");
    assert_eq!(raw["customField"].as_str(), Some("keep-me"));
    assert_eq!(raw["backupDir"], json!(bak_dir));
    assert_eq!(raw["backupKeep"], 5);
    let _ = fs::remove_dir_all(&root);
}

/// 写入 Electron 风格 `integrations.json` 与 SQLite `settings` 测试夹具。
fn write_electron_fixture(default_dir: &Path, cfg_dir: &Path, lib_dir: &Path, bak_dir: &Path) {
    seed_library_paper(cfg_dir, lib_dir, "Electron Migrated Paper");
    let conn = Connection::open(lib_dir.join("litboard.sqlite")).expect("open sqlite");
    conn.execute("INSERT OR REPLACE INTO settings(key, value) VALUES('uiLang', '\"en\"')", []).expect("lang");
    conn.execute("INSERT OR REPLACE INTO settings(key, value) VALUES('theme', '\"dark-nord\"')", []).expect("theme");
    conn.execute("INSERT OR REPLACE INTO settings(key, value) VALUES('autoSyncEnabled', 'false')", []).expect("sync");
    drop(conn);

    fs::write(default_dir.join("data-paths.json"), json!({
        "version": 1, "configDir": cfg_dir, "libraryDir": lib_dir, "backupDir": bak_dir, "backupKeep": 11
    }).to_string()).expect("locator");
    write_electron_integrations(cfg_dir);
}

/// 写入含受保护凭据的 Electron 集成配置。
fn write_electron_integrations(cfg_dir: &Path) {
    let bib_out = cfg_dir.join("synced.bib");
    let integ = json!({
        "nutstoreUrl": "https://dav.example.com/dav/", "nutstoreUser": "alice@example.com",
        "nutstorePassword": dpapi_encrypt_b64("webdav-pass-2026!"),
        "nutstoreFolder": "/MyLitBoard/", "nutstorePacing": "pro",
        "zoteroDataDir": "D:\\ZoteroData", "zoteroWebDavFolder": "zot-cloud",
        "bibExportPath": bib_out.to_string_lossy(),
        "renameTemplate": "{year}-{author}", "autoRenameOnImport": true,
        "translatorProvider": "deepseek", "translatorModel": "deepseek-chat", "translatorTarget": "en",
        "rankProvider": "easyscholar", "openalexEmail": "alice@uni.edu",
        "openalexApiKey": dpapi_encrypt_b64("oa-live-key"),
        "semanticscholarApiKey": dpapi_encrypt_b64("s2-live-key"),
        "tinyfishApiKey": dpapi_encrypt_b64("retired-tinyfish-key"),
        "embedApiKey": dpapi_encrypt_b64("retired-embed-key"),
        "agentActiveProviderId": "claude",
        "agentContextTokens": 128000, "agentMaxOutputTokens": 8192,
        "agentProviders": [
            { "id": "default", "name": "DeepSeek", "baseUrl": "https://api.deepseek.com/v1", "dialect": "chat", "models": ["deepseek-chat"], "activeModel": "deepseek-chat", "apiKey": dpapi_encrypt_b64("sk-ds-123") },
            { "id": "claude", "name": "Claude", "baseUrl": "https://api.anthropic.com/v1", "dialect": "messages", "models": ["claude-sonnet-4"], "activeModel": "claude-sonnet-4", "apiKey": dpapi_encrypt_b64("sk-ant-456") }
        ]
    });
    fs::write(cfg_dir.join("integrations.json"), serde_json::to_string_pretty(&integ).expect("json")).expect("write integ");
}

/// 校验迁移后的 DPAPI 凭据已写入受保护凭据库。
fn assert_migrated_credentials(state: &AppState) {
    #[cfg(windows)]
    {
        assert_eq!(state.credentials.get(CRED_WEBDAV_PASS).expect("wd").as_deref(), Some("webdav-pass-2026!"));
        assert_eq!(state.credentials.get(&cred_ai_provider_key("default")).expect("ds").as_deref(), Some("sk-ds-123"));
        assert_eq!(state.credentials.get(&cred_ai_provider_key("claude")).expect("cl").as_deref(), Some("sk-ant-456"));
        assert_eq!(state.credentials.get(CRED_OPENALEX).expect("oa").as_deref(), Some("oa-live-key"));
        assert_eq!(state.credentials.get(CRED_S2).expect("s2").as_deref(), Some("s2-live-key"));
        assert!(state.credentials.get("research:tinyfish").expect("tf").is_none());
        assert!(state.credentials.get("embed:api_key").expect("legacy").is_none());
    }
    #[cfg(not(windows))]
    let _ = state;
}

/// 验证 Electron 配置、SQLite `settings` 与真实 Windows DPAPI 密钥单向迁移。
#[test]
fn electron_integrations_and_dpapi_secrets_migrate_one_way() {
    let root = temp_root("migrate");
    let (default_dir, cfg_dir, lib_dir, bak_dir) = (root.join("def"), root.join("cfg"), root.join("lib"), root.join("bak"));
    for d in [&default_dir, &cfg_dir, &lib_dir, &bak_dir] { fs::create_dir_all(d).expect("mkdir"); }
    write_electron_fixture(&default_dir, &cfg_dir, &lib_dir, &bak_dir);

    let state = AppState::open_library_with_bootstrap(&cfg_dir, &lib_dir, Some(&default_dir)).expect("open");
    assert!(cfg_dir.join("settings.json").is_file() && cfg_dir.join("integrations.json").is_file());
    assert_eq!((state.settings.webdav_url.as_str(), state.settings.webdav_user.as_str()), ("https://dav.example.com/dav/", "alice@example.com"));
    assert_eq!((state.settings.webdav_folder.as_str(), state.settings.webdav_pacing.as_str()), ("MyLitBoard", "pro"));
    assert_eq!(state.settings.legacy_backup_dir, bak_dir.to_string_lossy());
    assert_eq!(state.settings.rank_provider, "easyscholar");
    assert_eq!((state.settings.active_provider_id.as_str(), state.settings.active_model.as_str()), ("claude", "claude-sonnet-4"));
    assert_eq!((state.settings.providers.len(), state.settings.providers[1].protocol.as_str()), (2, "anthropic"));
    assert_eq!((state.settings.theme_preset.as_str(), state.settings.language.as_str(), state.settings.auto_sync), ("dark-nord", "en", false));
    assert_migrated_credentials(&state);
    drop(state);
    let _ = fs::remove_dir_all(&root);
}

/// 验证 `integrations.json` 损坏时回退读取 `integrations.json.bak`。
#[test]
fn corrupt_integrations_falls_back_to_bak() {
    let root = temp_root("integ-bak");
    let (cfg_dir, lib_dir) = (root.join("cfg"), root.join("lib"));
    fs::create_dir_all(&cfg_dir).expect("mkdir cfg");
    fs::create_dir_all(&lib_dir).expect("mkdir lib");
    fs::write(cfg_dir.join("integrations.json"), "{corrupt json").expect("corrupt");
    fs::write(cfg_dir.join("integrations.json.bak"), r#"{"nutstoreUser":"bak@example.com","openalexEmail":"bak@uni.edu"}"#).expect("bak");

    let state = AppState::open_library(&cfg_dir, &lib_dir).expect("open");
    assert_eq!(state.settings.webdav_user, "bak@example.com");
    assert_eq!(state.settings.openalex_email, "bak@uni.edu");
    drop(state);
    let _ = fs::remove_dir_all(&root);
}

/// 验证变更后自动 `.bib` 重写、旧备份配置不触发新快照与在途同步退出守卫。
#[test]
fn auto_bib_sync_without_full_backups_and_inflight_close_guard() {
    let root = temp_root("housekeeping");
    let (cfg_dir, lib_dir, bak_dir) = (root.join("cfg"), root.join("lib"), root.join("bak"));
    for d in [&cfg_dir, &lib_dir, &bak_dir] { fs::create_dir_all(d).expect("mkdir"); }
    let bib_path = root.join("live-library.bib");
    seed_library_paper(&cfg_dir, &lib_dir, "Initial AutoBib Title");

    let cfg = AppSettings {
        config_dir: cfg_dir.to_string_lossy().into_owned(),
        library_dir: lib_dir.to_string_lossy().into_owned(),
        legacy_backup_dir: bak_dir.to_string_lossy().into_owned(),
        bib_export_path: bib_path.to_string_lossy().into_owned(),
        ..AppSettings::default()
    };
    save_settings_atomic(&cfg_dir, &cfg).expect("save settings");

    let mut app = LitBoardApp::open_library(&cfg_dir, &lib_dir).expect("open app");
    assert!(list_snapshots(&bak_dir).expect("snaps").is_empty(), "legacy backup path must not trigger a startup snapshot");

    let pid = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::SavePaperEdits(EditPaperDraft {
        paper_id: Some(pid.clone()), title: "Updated AutoBib Title".into(),
        authors: "Lin, Ze".into(), year: "2026".into(), venue: "Nature".into(),
        doi: "10.1000/seed".into(), tags: "Rust".into(), notes: String::new(),
        ..EditPaperDraft::default()
    }));
    let bib_text = fs::read_to_string(&bib_path).expect("read auto bib");
    assert!(bib_text.contains("Updated AutoBib Title"), "auto .bib should reflect edited title");

    app.state.dispatch(UiAction::ConfirmDeletePaper(pid));
    let bib_after_del = fs::read_to_string(&bib_path).expect("read auto bib after delete");
    assert!(!bib_after_del.contains("Updated AutoBib Title"), "deleted papers must be excluded from auto .bib");

    app.state.set_bg_in_flight_for_test(1);
    assert!(!app.close_requested(Window::named("main")), "in-flight background sync must block close");
    assert!(app.state.view.close_confirm_open);
    app.state.dispatch(UiAction::ConfirmQuit);
    assert!(app.close_requested(Window::named("main")), "confirmed quit must allow close");
    drop(app);

    let reopened = AppState::open_library(&cfg_dir, &lib_dir).expect("reopen");
    assert!(list_snapshots(&bak_dir).expect("snaps").is_empty(), "editing, closing and reopening must not create snapshots");
    drop(reopened);
    let _ = fs::remove_dir_all(&root);
}
