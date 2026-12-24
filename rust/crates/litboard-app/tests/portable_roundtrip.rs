//! 桌面同步便携配置的隔离往返回归测试。
#[allow(dead_code)]
mod common;
#[path = "portable_roundtrip/concurrent.rs"]
mod concurrent;
use common::MockWebDavServer;
use litboard_app::{AppState, settings_webdav::extract_portable_config};
use litboard_app::cred_vault::{CRED_RANK_EASYSCHOLAR, cred_ai_provider_key};
use litboard_sync::{PortableConfigPayload, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport, SyncError, decrypt_portable_config, encrypt_portable_config};
use litboard_platform::{CredentialStore, MemoryCredentialStore, PlatformError};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use litboard_ui::{SettingsAction, UiAction};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FOLDER: &str = "https://dav.example.com/dav/LitBoard";
const CONFIG: &str = "https://dav.example.com/dav/LitBoard/config/litboard-config.enc";
const LIBRARY: &str = "https://dav.example.com/dav/LitBoard/litboard-library.json";
const PASS: &str = "offline";
#[derive(Clone)]
struct Server(Arc<Mutex<MockWebDavServer>>);
impl WebDavTransport for Server {
    /// 转发至共用内存服务端。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        self.0.lock().unwrap().execute(req)
    }
}

/// 配置隔离桌面实例及本地测试传输。
fn device(root: &std::path::Path, server: Server) -> AppState {
    let mut app = AppState::open_library(&root.join("cfg"), &root.join("lib")).unwrap();
    app.set_webdav_transport(Box::new(server));
    app.view.settings.webdav_url = "https://dav.example.com/dav/".into();
    app.view.settings.webdav_user = "test".into();
    app.view.settings.webdav_password_draft = PASS.into();
    app.view.settings.webdav_folder = "LitBoard".into();
    app.view.settings.webdav_pacing = "unlimited".into();
    app
}

/// 执行同步并检查桌面结果。
fn sync(app: &mut AppState) {
    app.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    app.wait_for_background_jobs(Duration::from_secs(30));
    assert!(app.view.sync_status.contains("云同步完成"), "{}", app.view.sync_status);
}

/// 首次同步后修改服务商，第二次同步保留本地选择。
#[test]
fn rank_provider_saved_after_first_sync_survives_second_sync() {
    let temp = tempfile::tempdir().unwrap();
    let server = seeded_server();
    let mut app = device(temp.path(), server.clone());
    sync(&mut app);
    app.view.settings.rank_provider = "easyscholar".into();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    assert_eq!(app.settings.rank_provider, "easyscholar");
    sync(&mut app);
    assert_eq!(app.settings.rank_provider, "easyscholar");
    assert_eq!(remote_config(&server).rank_provider, "easyscholar");
}

/// 构造已有一篇文献的隔离内存服务端。
fn seeded_server() -> Server {
    let ws = litboard_model::normalize_workspace(serde_json::from_value(serde_json::json!({"papers":[{"id":"sample","title":"Sample paper","updatedAt":1234}]})).unwrap());
    Server(Arc::new(Mutex::new(MockWebDavServer::with_remote(FOLDER, &ws, &[]))))
}

/// 注入模拟旧版加密配置。
fn put_config(server: &Server, value: serde_json::Value) {
    let payload: PortableConfigPayload = serde_json::from_value(value).unwrap();
    let sealed = encrypt_portable_config(&payload, PASS, 1).unwrap();
    let mut dav = server.0.lock().unwrap();
    dav.seq += 1;
    let etag = format!("\"seed-{}\"", dav.seq);
    dav.files.insert(CONFIG.into(), (sealed.into_bytes(), etag));
}

/// 读取隔离服务端的加密配置。
fn remote_config(server: &Server) -> PortableConfigPayload {
    let dav = server.0.lock().unwrap();
    decrypt_portable_config(std::str::from_utf8(&dav.files[CONFIG].0).unwrap(), PASS).unwrap()
}

/// 生成旧版服务商与用户便携偏好。
fn legacy(version: i64, address: &str) -> serde_json::Value {
    serde_json::json!({"version": 2, "updatedAt": version, "rankProvider": "scigreat",
        "translatorProvider": "volc", "translatorTarget": "zh", "zoteroWebDavFolder": "ArchiveA",
        "activeProvider": "lab", "activeModel": "sample-b", "renameTemplate": "{title}",
        "agentProviders": [{"id": "lab", "name": "Lab", "baseUrl": address,
            "dialect": "messages", "models": ["sample-a", "sample-b"], "apiKey": "synthetic-ai-key", "futureProviderField": 7}],
        "easyscholarApiKey": "synthetic-old-rank", "trashRetentionDays": 20, "autoWriteBack": true,
        "proxyPrefix": "https://proxy.example.invalid/", "futureSetting": "kept", "embedApiKey": "retired", "tinyfishApiKey": "retired"})
}

/// 检查首次拉取的旧版协议与运行时选项。
fn assert_legacy_runtime(app: &AppState) {
    assert_eq!(app.settings.zotero_webdav_folder, "ArchiveA");
    assert_eq!(app.view.settings.zotero_webdav_folder, "ArchiveA");
    assert_eq!(app.settings.active_provider_id, "lab");
    assert_eq!(app.settings.active_model, "sample-b");
    assert_eq!(app.view.agent.model_name, "sample-b");
    assert_eq!(app.settings.providers[0].protocol, "anthropic");
    assert!(app.credentials.get(&cred_ai_provider_key("lab")).unwrap().as_deref() == Some("synthetic-ai-key"));
}

/// 旧版拉取、轮换、重开与重复同步零写入。
#[test]
fn legacy_pull_and_rotation_roundtrip_without_repeated_writes() {
    let temp = tempfile::tempdir().unwrap();
    let server = seeded_server();
    put_config(&server, legacy(1000, "https://lab.example.invalid/v1"));
    let mut app = device(temp.path(), server.clone());
    app.view.settings.elsevier_key_draft = "synthetic-local-only".into();
    sync(&mut app);
    assert_legacy_runtime(&app);
    let previous = app.settings.config_updated_at;
    app.view.settings.rank_provider = "easyscholar".into();
    app.view.settings.rank_key_draft = "synthetic-rotated-rank".into();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    let revision = app.settings.config_updated_at;
    assert!(revision > previous);
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    assert_eq!(app.settings.config_updated_at, revision);
    drop(app);
    let mut app = device(temp.path(), server.clone());
    sync(&mut app);
    assert_portable_rotation(&server, &app);
    assert_no_rewrite(&mut app, &server, &temp.path().join("lib/litboard.sqlite"));
    let other = tempfile::tempdir().unwrap();
    let mut device_b = device(other.path(), server.clone());
    sync(&mut device_b);
    assert_legacy_runtime(&device_b);
    assert_portable_rotation(&server, &device_b);
}

/// 检查轮换后云端及本机保留兼容字段。
fn assert_portable_rotation(server: &Server, app: &AppState) {
    let remote = remote_config(server);
    assert_eq!(app.settings.rank_provider, "easyscholar");
    assert_eq!(remote.rank_provider, "easyscholar");
    assert!(remote.easyscholar_api_key == "synthetic-rotated-rank");
    assert!(app.credentials.get(CRED_RANK_EASYSCHOLAR).unwrap().as_deref() == Some("synthetic-rotated-rank"));
    assert_eq!(remote.extra["futureSetting"], "kept");
    assert_eq!(remote.extra["trashRetentionDays"], 20);
    assert_eq!(remote.extra["autoWriteBack"], true);
    assert_eq!(remote.extra["proxyPrefix"], "https://proxy.example.invalid/");
    assert!(!remote.extra.contains_key("embedApiKey") && !remote.extra.contains_key("tinyfishApiKey"));
    assert_eq!(remote.agent_providers[0].extra["futureProviderField"], 7);
    assert_eq!(remote.agent_providers[0].extra["dialect"], "messages");
    assert_eq!(remote.agent_providers[0].extra["activeModel"], "sample-b");
}

/// 重复同步禁止本机库写入及云端重复上传。
fn assert_no_rewrite(app: &mut AppState, server: &Server, db_path: &std::path::Path) {
    let db = rusqlite::Connection::open(db_path).unwrap();
    db.execute_batch("CREATE TRIGGER no_rewrite BEFORE DELETE ON papers BEGIN SELECT RAISE(ABORT,'unexpected rewrite'); END;").unwrap();
    let (seq, etag) = { let dav = server.0.lock().unwrap(); (dav.seq, dav.files[LIBRARY].1.clone()) };
    let revision = app.settings.config_updated_at;
    let data_version: i64 = db.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap();
    sync(app);
    let after: i64 = db.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap();
    assert_eq!(after, data_version, "重复同步写入了本机文献库");
    let dav = server.0.lock().unwrap();
    assert_eq!(dav.seq, seq);
    assert_eq!(dav.files[LIBRARY].1, etag);
    assert_eq!(app.settings.config_updated_at, revision);
}

/// 更换服务地址后不能使用旧地址的密钥。
#[test]
fn changed_endpoint_never_reuses_old_key() {
    let temp = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let server = seeded_server();
    put_config(&server, legacy(1000, "https://first.example.invalid/v1"));
    let mut a = device(temp.path(), server.clone());
    let mut b = device(other.path(), server.clone());
    sync(&mut a);
    sync(&mut b);
    a.view.settings.providers[0].base_url = "https://second.example.invalid/v1".into();
    a.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    assert!(!a.view.settings.providers[0].has_api_key);
    sync(&mut a);
    assert!(remote_config(&server).agent_providers[0].api_key.is_empty());
    sync(&mut b);
    assert_eq!(b.settings.providers[0].base_url, "https://second.example.invalid/v1");
    assert!(b.credentials.get(&cred_ai_provider_key("lab")).unwrap().is_none());
}

/// 设置写入失败应保留旧凭据和待保存草稿。
#[test]
fn settings_write_failure_rolls_back_credentials_and_revision() {
    let temp = tempfile::tempdir().unwrap();
    let server = seeded_server();
    let mut app = device(temp.path(), server.clone());
    put_config(&server, legacy(1000, "https://lab.example.invalid/v1"));
    sync(&mut app);
    let path = temp.path().join("cfg/settings.json");
    let saved = path.with_extension("saved");
    std::fs::rename(&path, &saved).unwrap();
    std::fs::create_dir(&path).unwrap();
    let revision = app.settings.config_updated_at;
    app.view.settings.rank_provider = "easyscholar".into();
    app.view.settings.rank_key_draft = "synthetic-new".into();
    let effect = app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    assert!(effect.toast.is_some());
    assert_eq!(app.settings.rank_provider, "scigreat");
    assert_eq!(app.settings.config_updated_at, revision);
    assert!(app.credentials.get(CRED_RANK_EASYSCHOLAR).unwrap().as_deref() == Some("synthetic-old-rank"));
    assert!(!app.view.settings.rank_key_draft.is_empty());
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&saved, &path).unwrap();
    sync(&mut app);
    assert!(app.settings.config_updated_at > revision);
    assert!(remote_config(&server).easyscholar_api_key == "synthetic-new");
}

struct FaultVault { values: MemoryCredentialStore, reject: Arc<AtomicBool> }
impl CredentialStore for FaultVault {
    /// 返回故障凭据桩名称。
    fn backend_name(&self) -> &'static str { "fault-vault" }
    /// 读取合成凭据。
    fn get(&self, key: &str) -> Result<Option<String>, PlatformError> { self.values.get(key) }
    /// 按设定模拟凭据写入异常。
    fn set(&self, key: &str, value: &str) -> Result<(), PlatformError> {
        if key == CRED_RANK_EASYSCHOLAR && self.reject.load(Ordering::SeqCst) { return Err(PlatformError::Credential("injected write failure".into())); }
        self.values.set(key, value)
    }
    /// 删除合成凭据。
    fn delete(&self, key: &str) -> Result<(), PlatformError> { self.values.delete(key) }
}

/// 云端回写遇到凭据失败时提示并允许恢复。
#[test]
fn pulled_credential_write_failure_is_visible_and_retryable() {
    let temp = tempfile::tempdir().unwrap();
    let server = seeded_server();
    let mut app = device(temp.path(), server.clone());
    let reject = Arc::new(AtomicBool::new(true));
    app.credentials = Box::new(FaultVault { values: MemoryCredentialStore::new(), reject: reject.clone() });
    put_config(&server, legacy(1000, "https://lab.example.invalid/v1"));
    app.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    app.wait_for_background_jobs(Duration::from_secs(30));
    assert!(app.view.sync_status.contains("保存凭据失败"));
    assert_eq!(app.settings.config_updated_at, 0);
    assert_eq!(app.settings.active_provider_id, "openai");
    assert!(app.credentials.get(&cred_ai_provider_key("lab")).unwrap().is_none());
    reject.store(false, Ordering::SeqCst);
    sync(&mut app);
    assert_legacy_runtime(&app);
}

struct RejectPut { server: Server, status: Arc<AtomicU16> }
impl WebDavTransport for RejectPut {
    /// 仅在便携配置提交处注入服务端失败。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        let status = self.status.load(Ordering::SeqCst);
        if status != 0 && req.url == CONFIG && req.method == WebDavMethod::Put {
            return Ok(WebDavResponse { status, headers: Default::default(), body: Vec::new() });
        }
        self.server.execute(req)
    }
}

/// 强版本冲突和远端写失败不会丢失本地修改。
#[test]
fn remote_write_rejection_preserves_local_change() {
    let temp = tempfile::tempdir().unwrap();
    let server = seeded_server();
    let mut app = device(temp.path(), server.clone());
    sync(&mut app);
    let status = Arc::new(AtomicU16::new(412));
    app.set_webdav_transport(Box::new(RejectPut { server: server.clone(), status: status.clone() }));
    app.view.settings.rank_provider = "easyscholar".into();
    for failure in [412, 500] {
        status.store(failure, Ordering::SeqCst);
        app.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
        app.wait_for_background_jobs(Duration::from_secs(30));
        assert!(app.view.sync_status.contains("失败"));
        assert_eq!(app.settings.rank_provider, "easyscholar");
        assert_eq!(remote_config(&server).rank_provider, "scigreat");
    }
    status.store(0, Ordering::SeqCst);
    sync(&mut app);
    assert_eq!(remote_config(&server).rank_provider, "easyscholar");
}
