//! 临时库验证偏好迁移、设置保护与重开。

use litboard_app::AppState;
use litboard_ui::{SettingsAction, ThemePreset, UiAction, UiAppearance, UiLanguage};
use cpui::{App, Window};
use litboard_app::LitBoardApp;
use litboard_app::cred_vault::CRED_WEBDAV_PASS;
use std::fs;

/// 检查旧库权限与未知值。
#[test]
fn legacy_permissions() {
    for (mode, expected) in [("ask", "ask"), ("auto", "auto"), ("full", "full"), ("custom-unknown", "ask")] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        drop(litboard_library::WorkspaceService::open(root, root).unwrap());
        let db = rusqlite::Connection::open(root.join("litboard.sqlite")).unwrap();
        db.execute("INSERT OR REPLACE INTO settings(key,value) VALUES('agentPermissionMode',?1)",
            [serde_json::json!(mode).to_string()]).unwrap();
        drop(db);
        let app = AppState::open_library(root, root).unwrap();
        assert_eq!(app.settings.permission_mode, expected, "{mode}");
    }
}

/// 保留损坏设置和读取失败的原文件。
#[test]
fn unavailable_settings() {
    for invalid in [b"{truncated".as_slice(), b"\xff", b"[]", b"{\"providers\":55}"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("settings.json");
        fs::write(&path, invalid).unwrap();
        let mut app = AppState::open_library(root, root).unwrap();
        let fx = app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
        assert_eq!(fs::read(&path).unwrap(), invalid);
        assert!(fx.toast.is_some());
    }
}

/// 检查主题切换与快捷键清空重开。
#[test]
fn reopen_theme_and_shortcut() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut app = AppState::open_library(root, root).unwrap();
    app.view.settings.shortcut_pdf_only = "Alt+P".into();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    app.view.settings.shortcut_pdf_only.clear();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    app.dispatch(UiAction::SetThemePreset(ThemePreset::Nord));
    drop(app);
    let app = AppState::open_library(root, root).unwrap();
    assert_eq!(app.view.theme_preset, ThemePreset::Nord);
    assert_eq!(app.view.settings.shortcut_pdf_only, "Ctrl+Shift+P");
}

/// 验证旧浏览器损坏和其他设置迁移。
#[cfg(windows)]
#[test]
fn legacy_storage_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    drop(litboard_library::WorkspaceService::open(root, root).unwrap());
    let db = rusqlite::Connection::open(root.join("litboard.sqlite")).unwrap();
    db.execute("INSERT OR REPLACE INTO settings(key,value) VALUES('uiLang', '\"en\"')", []).unwrap();
    drop(db);
    fs::create_dir_all(root.join("Local Storage/leveldb")).unwrap();
    fs::write(root.join("integrations.json"), r#"{"openalexEmail":"legacy@example.org"}"#).unwrap();
    let mut app = AppState::open_library_with_bootstrap(root, root, Some(root)).unwrap();
    assert_eq!(app.settings.openalex_email, "legacy@example.org");
    assert!(!root.join("settings.json").exists());
    assert!(app.dispatch(UiAction::Settings(SettingsAction::SaveNow)).toast.is_some());
    assert!(!root.join("settings.json").exists());
    drop(app);
    fs::remove_dir_all(root.join("Local Storage")).unwrap();
    let app = AppState::open_library_with_bootstrap(root, root, Some(root)).unwrap();
    assert_eq!(app.settings.openalex_email, "legacy@example.org");
    assert!(root.join("settings.json").exists());
}

/// 偏好和原有引文配置共同重开。
#[test]
fn layout_and_appearance() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut app = AppState::open_library(root, root).unwrap();
    app.settings.citation_style = "custom".into();
    app.settings.custom_csl_styles.insert("sample".into(), "sample style".into());
    app.settings.word_doc_styles.insert("doc".into(), "sample".into());
    app.view.left_sidebar_width = 296.0;
    app.view.right_sidebar_width = 450.0;
    app.view.stats_collapsed = true;
    app.view.expanded_folders.clear();
    app.view.gov.show_col_doi = true;
    app.view.column_layout.widths.insert("doi".into(), 173);
    app.view.column_layout.hidden.insert("authors".into());
    app.dispatch(UiAction::ToggleLeftSidebar);
    app.dispatch(UiAction::ToggleRightSidebar);
    app.dispatch(UiAction::SetAppearance(UiAppearance::Dark));
    drop(app);
    let app = AppState::open_library(root, root).unwrap();
    assert_eq!(app.view.appearance, UiAppearance::Dark);
    assert!(app.view.left_sidebar_collapsed && app.view.right_sidebar_collapsed && app.view.stats_collapsed);
    assert_eq!((app.view.left_sidebar_width, app.view.right_sidebar_width), (296.0, 450.0));
    assert!(app.view.expanded_folders.is_empty());
    assert_eq!(app.settings.citation_style, "custom");
    assert_eq!(app.settings.custom_csl_styles["sample"], "sample style");
    assert_eq!(app.settings.word_doc_styles["doc"], "sample");
    assert_column_reset(app, root);
}

/// 恢复默认列并重开核对。
fn assert_column_reset(mut app: AppState, root: &std::path::Path) {
    assert!(app.view.gov.show_col_doi && app.view.column_layout.hidden.contains("authors"));
    assert_eq!(app.view.column_layout.widths["doi"], 173);
    app.view.reset_table_columns();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    drop(app);
    let app = AppState::open_library(root, root).unwrap();
    assert!(!app.view.gov.show_col_doi && app.view.column_layout.widths.is_empty());
}

/// 关窗冲刷密钥并在失败时保留草稿。
#[test]
fn close_flushes_drafts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut app = LitBoardApp::open_library(root, root).unwrap();
    app.state.view.settings_open = true;
    app.state.view.settings.webdav_password_draft = "test-only-password".into();
    fs::create_dir(root.join("settings.json")).unwrap();
    assert!(!app.close_requested(Window::named("main")));
    assert!(app.state.view.status_banner.is_some());
    assert_eq!(app.state.credentials.get(CRED_WEBDAV_PASS).unwrap(), None);
    assert_eq!(app.state.view.settings.webdav_password_draft, "test-only-password");
    fs::remove_dir(root.join("settings.json")).unwrap();
    assert!(app.close_requested(Window::named("main")));
    assert!(!fs::read_to_string(root.join("settings.json")).unwrap().contains("test-only-password"));
    drop(app);
    let app = AppState::open_library(root, root).unwrap();
    assert_eq!(app.credentials.get(CRED_WEBDAV_PASS).unwrap().as_deref(), Some("test-only-password"));
}

/// 旧协议自动推断和显式配置优先级。
#[test]
fn legacy_protocol() {
    for (base, model, dialect, expected) in [
        ("https://example.org/v1/responses/", "test", "", "openai_responses"),
        ("https://example.org/v1/messages", "test", "", "anthropic"),
        ("https://opencode.ai/zen", "qwen-3", "auto", "anthropic"),
        ("https://opencode.ai/zen", "gpt-5", "", "openai_responses"),
        ("https://api.anthropic.com/v1", "test", "chat", "openai_chat"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let settings = serde_json::json!({"agentBaseUrl":base,"agentModel":model,"agentApiDialect":dialect});
        fs::write(root.join("integrations.json"), settings.to_string()).unwrap();
        let app = AppState::open_library(root, root).unwrap();
        assert_eq!(app.settings.providers[0].protocol, expected);
    }
}

/// 注入系统语言并检查手动设置优先级。
#[test]
fn system_language() {
    use litboard_app::app_settings::language_with_system;
    assert_eq!(language_with_system("auto", || Some("en-GB".into())), UiLanguage::EnUs);
    assert_eq!(language_with_system("auto", || Some("zh-CN".into())), UiLanguage::ZhCn);
    assert_eq!(language_with_system("zh-CN", || Some("en-US".into())), UiLanguage::ZhCn);
}

/// 旧浏览器真实夹具通过归属确认后迁移。
#[cfg(windows)]
#[test]
#[ignore = "需要本地 Electron 合成夹具"]
fn browser_fixture() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = std::path::PathBuf::from(std::env::var_os("LITBOARD_LEGACY_STORAGE_FIXTURES").unwrap()).join("prefs");
    let target = root.join("Local Storage/leveldb");
    fs::create_dir_all(&target).unwrap();
    for file in fs::read_dir(source.join("Local Storage/leveldb")).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), target.join(file.file_name())).unwrap();
    }
    let svc = litboard_library::WorkspaceService::open(root, root).unwrap();
    svc.set_read_position("uiLang", &serde_json::json!("en")).unwrap();
    drop(svc);
    let app = AppState::open_library_with_bootstrap(root, root, Some(root)).unwrap();
    assert_eq!(app.view.theme_preset, ThemePreset::Nord);
    assert_eq!(app.view.settings.font_scale_pct, 120);
    assert_eq!((app.view.left_sidebar_width, app.view.right_sidebar_width), (284.0, 416.0));
    assert!(app.view.right_sidebar_collapsed && !app.view.left_sidebar_collapsed);
    assert_eq!(app.view.settings.shortcut_bibkey, "alt+b");
    assert!(app.view.gov.show_col_doi);
    assert_eq!(app.view.column_layout.widths["doi"], 173);
    assert!(app.settings.pdf_find_case_sensitive && !app.settings.pdf_find_whole_word);
}
