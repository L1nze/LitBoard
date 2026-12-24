//! 隔离验证同步期间保存、旧版迁移以及凭据读取失败。
use super::*;
use std::sync::mpsc::{self, Receiver, Sender};

struct PauseGet { server: Server, ready: Option<Sender<()>>, release: Receiver<()> }
impl WebDavTransport for PauseGet {
    /// 暂停配置读取以模拟本机并发编辑。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        if req.method == WebDavMethod::Get && req.url == CONFIG && let Some(ready) = self.ready.take() {
            ready.send(()).unwrap();
            self.release.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        self.server.execute(req)
    }
}

/// 云端高版本回执不可撤回同步中的本机保存。
#[test]
fn concurrent_local_save_survives_future_remote_revision() {
    let temp = tempfile::tempdir().unwrap();
    let server = seeded_server();
    let mut app = device(temp.path(), server.clone());
    sync(&mut app);
    let future = app.settings.config_updated_at + 100_000;
    put_config(&server, legacy(future, "https://lab.example.invalid/v1"));
    let (ready, wait) = mpsc::channel();
    let (resume, release) = mpsc::channel();
    app.set_webdav_transport(Box::new(PauseGet { server: server.clone(), ready: Some(ready), release }));
    app.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    app.view.settings.rank_provider = "easyscholar".into();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    resume.send(()).unwrap();
    app.wait_for_background_jobs(Duration::from_secs(30));
    assert!(app.view.sync_status.contains("本机便携配置已修改"));
    assert_eq!(app.settings.rank_provider, "easyscholar");
    assert!(app.settings.config_updated_at > future);
    sync(&mut app);
    assert_eq!(remote_config(&server).rank_provider, "easyscholar");
}

/// 未保存密钥仍绑定输入时的期刊服务商。
#[test]
fn pending_secret_draft_stays_bound_to_original_provider() {
    let temp = tempfile::tempdir().unwrap();
    let server = seeded_server();
    let mut app = device(temp.path(), server.clone());
    sync(&mut app);
    let future = app.settings.config_updated_at + 100_000;
    let mut next = legacy(future, "https://lab.example.invalid/v1");
    next["rankProvider"] = "easyscholar".into();
    put_config(&server, next);
    let (ready, wait) = mpsc::channel();
    let (resume, release) = mpsc::channel();
    app.set_webdav_transport(Box::new(PauseGet { server: server.clone(), ready: Some(ready), release }));
    app.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    app.view.settings.rank_key_draft = "synthetic-unsaved".into();
    resume.send(()).unwrap();
    app.wait_for_background_jobs(Duration::from_secs(30));
    assert!(app.view.sync_status.contains("未保存的便携输入"));
    assert_eq!(app.view.settings.rank_provider, "scigreat");
    assert!(!app.view.settings.rank_key_draft.is_empty());
    sync(&mut app);
    let remote = remote_config(&server);
    assert!(remote.scigreat_api_key == "synthetic-unsaved");
    assert!(remote.easyscholar_api_key == "synthetic-old-rank");
}

/// 迁移旧版磁盘设置及时间戳，不引入停用字段。
#[test]
fn electron_local_revision_and_compatible_fields_migrate() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = temp.path().join("cfg");
    let lib = temp.path().join("lib");
    std::fs::create_dir_all(&cfg).unwrap();
    let now = 9_000_000_000_000_i64;
    let raw = serde_json::json!({"configUpdatedAt": now, "agentActiveProviderId": "lab",
        "agentProviders": [{"id":"lab","baseUrl":"https://lab.example.invalid/v1","dialect":"responses","models":["sample-a","sample-b"],"activeModel":"sample-b"}],
        "zoteroWebDavFolder":"ArchiveA","rankProvider":"easyscholar","trashRetentionDays":15,"autoWriteBack":true});
    std::fs::write(cfg.join("integrations.json"), serde_json::to_vec(&raw).unwrap()).unwrap();
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    assert_eq!(app.settings.config_updated_at, now);
    assert!(!app.settings.portable_first_pull);
    assert_eq!(app.settings.active_model, "sample-b");
    assert_eq!(app.settings.providers[0].protocol, "openai_responses");
    let payload = extract_portable_config(&app.settings, app.credentials.as_ref()).unwrap();
    assert_eq!(payload.extra["trashRetentionDays"], 15);
    assert_eq!(payload.extra["autoWriteBack"], true);
    app.view.settings.rank_provider = "scigreat".into();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    assert_eq!(app.settings.config_updated_at, now + 1);
}

struct ReadFault;
impl CredentialStore for ReadFault {
    /// 返回读取故障桩名称。
    fn backend_name(&self) -> &'static str { "read-fault" }
    /// 模拟凭据读取失败。
    fn get(&self, _: &str) -> Result<Option<String>, PlatformError> { Err(PlatformError::Credential("injected read failure".into())) }
    /// 此测试不会写入凭据。
    fn set(&self, _: &str, _: &str) -> Result<(), PlatformError> { unreachable!() }
    /// 此测试不会删除凭据。
    fn delete(&self, _: &str) -> Result<(), PlatformError> { unreachable!() }
}

/// 凭据读取错误必须阻止同步并提示用户。
#[test]
fn unreadable_credentials_abort_before_network() {
    let temp = tempfile::tempdir().unwrap();
    let server = seeded_server();
    let mut app = device(temp.path(), server.clone());
    app.credentials = Box::new(ReadFault);
    let effect = app.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    assert!(effect.toast.as_deref().unwrap_or("").contains("读取凭据失败"));
    assert!(!server.0.lock().unwrap().files.contains_key(CONFIG));
    assert_eq!(app.settings.config_updated_at, 0);
}
