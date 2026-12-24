//! 用临时文献库和离线传输桩验证 WebDAV 子目录边界及换端确认。

use litboard_app::AppState;
use litboard_app::app_settings::AppSettings;
use litboard_app::cred_vault::CRED_WEBDAV_PASS;
use litboard_app::settings_projection::{project_settings_view, sync_view_to_settings};
use litboard_app::settings_webdav::{
    build_sync_plan_from_remote, build_webdav_options, build_webdav_sync_env, test_webdav_login,
};
use litboard_model::WorkspaceSnapshot;
use litboard_platform::{CredentialStore, MemoryCredentialStore};
use litboard_sync::ledger_store::{SyncState, remote_key};
use litboard_sync::webdav::ensure_remote_folder_chain;
use litboard_sync::{SyncError, SyncMode, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport};
use litboard_ui::{SettingsAction, UiAction};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BASE: &str = "https://dav.example.invalid/dav";
const INVALID_FOLDERS: &[&str] = &[
    "组?x", "组#x", "组/空\u{0001}格", "组/间\t隔", "组/间\u{007f}隔", "组//库", "组/./库",
    "组/../库", "组\\..\\库", "组/%2e%2E/库", "组/.%2e/库", "组/%252e%252e/库",
    "组/%2f库", "组/%5C库", "组/%252f库", "组/%00库", "组/%0a库", "组/%C2%85库", "组/%GG",
];

#[derive(Clone, Default)]
struct DavStub(Arc<Mutex<Vec<(WebDavMethod, String)>>>);

impl WebDavTransport for DavStub {
    /// 记录地址并模拟可访问的空云端。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        self.0.lock().unwrap().push((request.method, request.url));
        let status = match request.method {
            WebDavMethod::Get => 404,
            WebDavMethod::Propfind => 207,
            WebDavMethod::Mkcol => 201,
            _ => return Err(SyncError::Transport("出现意外的 WebDAV 请求".into())),
        };
        Ok(WebDavResponse { status, headers: Default::default(), body: Vec::new() })
    }
}

/// 建立带合成凭据的旧配置。
fn old_config(folder: &str) -> (AppSettings, MemoryCredentialStore) {
    let settings = AppSettings {
        webdav_url: format!("{BASE}/"), webdav_user: "tester".into(),
        webdav_folder: folder.into(), auto_sync: false, ..Default::default()
    };
    let credentials = MemoryCredentialStore::new();
    credentials.set(CRED_WEBDAV_PASS, "fixture-password").unwrap();
    (settings, credentials)
}

/// 验证无效草稿拦住保存、登录和同步。
#[test]
fn invalid_folder_preserves_saved_settings_and_credentials() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("cfg");
    let mut app = AppState::open_library(&config, &root.path().join("library")).unwrap();
    app.credentials = Box::new(MemoryCredentialStore::new());
    app.view.settings.webdav_url = BASE.into();
    app.view.settings.webdav_user = "tester".into();
    app.view.settings.webdav_folder = " /资料\\论文/ ".into();
    app.view.settings.webdav_password_draft = "old-fixture-password".into();
    app.view.settings.auto_sync = false;
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    assert_eq!(app.settings.webdav_folder, "资料/论文");
    assert_eq!(app.view.settings.webdav_folder, "资料/论文");
    let saved = std::fs::read(config.join("settings.json")).unwrap();
    let transport = DavStub::default();
    app.set_webdav_transport(Box::new(transport.clone()));
    app.view.settings.webdav_folder = "资料/%2e%2e/论文".into();
    app.view.settings.webdav_password_draft = "new-fixture-password".into();
    for action in [SettingsAction::SaveNow, SettingsAction::TestWebDav, SettingsAction::RunSyncNow] {
        app.dispatch(UiAction::Settings(action));
        app.wait_for_background_jobs(Duration::from_secs(3));
        assert!(app.view.settings.save_status.contains("同步目录格式无效"));
    }
    assert!(transport.0.lock().unwrap().is_empty());
    assert_eq!(std::fs::read(config.join("settings.json")).unwrap(), saved);
    assert_eq!(app.settings.webdav_folder, "资料/论文");
    assert_eq!(app.credentials.get(CRED_WEBDAV_PASS).unwrap().as_deref(), Some("old-fixture-password"));
}

/// 核对旧配置及旧版 UTF-16 长度上限。
#[test]
fn old_folder_rules_apply_before_constructing_requests() {
    let root = tempfile::tempdir().unwrap();
    for folder in ["", "  \t", "  ///  ", "\\\\"] {
        let (mut settings, credentials) = old_config(folder);
        let opts = build_webdav_options(&settings, &credentials).unwrap();
        assert_eq!(opts.folder_url, format!("{BASE}/LitBoard"));
        let mut view = project_settings_view(&settings, &credentials, &Default::default());
        sync_view_to_settings(&mut settings, &mut view, &credentials).unwrap();
        assert_eq!(settings.webdav_folder, "LitBoard");
        assert_eq!(view.webdav_folder, "LitBoard");
    }
    for folder in INVALID_FOLDERS.iter().copied().chain(["字".repeat(201), "😀".repeat(101)].iter().map(String::as_str)) {
        let (settings, credentials) = old_config(folder);
        assert!(build_webdav_options(&settings, &credentials).is_err(), "{folder:?}");
        assert!(build_webdav_sync_env(&settings, &credentials, root.path(), false).is_err());
    }
    for folder in ["字".repeat(200), "😀".repeat(100)] {
        let (settings, credentials) = old_config(&folder);
        assert_eq!(build_webdav_options(&settings, &credentials).unwrap().folder_url, format!("{BASE}/{folder}"));
    }
}

/// 核对多层中文、编码与远端目录链。
#[test]
fn login_identity_and_creation_share_the_folder_chain() {
    let root = tempfile::tempdir().unwrap();
    let (settings, credentials) = old_config(" /课题 /中文\\旧%20库%25%3F/");
    let env = build_webdav_sync_env(&settings, &credentials, root.path(), false).unwrap();
    let mut transport = DavStub::default();
    let folder = format!("{BASE}/课题%20/中文/旧%20库%25%3F");
    assert_eq!(env.opts.folder_url, folder);
    assert_eq!(env.opts.attachments_url, format!("{folder}/attachments"));
    assert_eq!(remote_key(&env.opts), format!("tester\n{folder}/litboard-library.json"));
    assert!(test_webdav_login(&mut transport, &env).unwrap().contains("登录成功"));
    ensure_remote_folder_chain(&mut transport, &env.base_url, &env.relative_folder,
        &env.opts.headers, &mut Default::default()).unwrap();
    assert_eq!(*transport.0.lock().unwrap(), [
        (WebDavMethod::Get, format!("{folder}/litboard-library.json")),
        (WebDavMethod::Propfind, folder.clone()),
        (WebDavMethod::Mkcol, format!("{BASE}/课题%20")),
        (WebDavMethod::Mkcol, format!("{BASE}/课题%20/中文")),
        (WebDavMethod::Mkcol, folder),
    ]);
}

/// 确认旧根目录身份只能触发换端确认。
#[test]
fn old_root_identity_requires_confirmation_at_default_subfolder() {
    let root = tempfile::tempdir().unwrap();
    let (settings, credentials) = old_config("///");
    let env = build_webdav_sync_env(&settings, &credentials, root.path(), false).unwrap();
    let workspace: WorkspaceSnapshot = serde_json::from_str("{}").unwrap();
    let previous = SyncState {
        remote_key: format!("tester\n{BASE}/litboard-library.json"), workspace: workspace.clone(),
        pins: Default::default(), restored: false,
    };
    let transport = DavStub::default();
    let plan = build_sync_plan_from_remote(transport.clone(), &env, Some(previous), workspace, SyncMode::Sync, 0).unwrap();
    assert!(plan.requires_resolution);
    let warning = plan.review_warning.unwrap();
    assert!(warning.contains("同步目标已更换"));
    assert!(warning.contains(&env.opts.file_url));
    assert_eq!(*transport.0.lock().unwrap(), [
        (WebDavMethod::Get, format!("{BASE}/LitBoard/litboard-library.json")),
    ]);
}
