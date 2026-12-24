//! 身份绑定、旧台账、损坏恢复及预览切换的离线回归。
use super::*;
use litboard_sync::ledger_store::{load_remote_ledger, load_sync_state, remote_key};
use litboard_app::settings_webdav::build_webdav_options;

/// 模拟真实限流响应，验证自动续传不会跨账户。
struct PausedCloud;
impl WebDavTransport for PausedCloud {
    /// 模拟限流，不发网络请求。
    fn execute(&mut self, _: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        Ok(WebDavResponse { status: 429, headers: std::collections::BTreeMap::from([("retry-after".into(), "60".into())]), body: Vec::new() })
    }
}

/// 限流状态与自动续传均按账号隔离。
#[test]
fn pause_and_retry_do_not_cross_accounts() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    let mut app = open(tmp.path(), &cloud);
    app.set_webdav_transport(Box::new(PausedCloud));
    act(&mut app, SettingsAction::RunSyncNow);
    assert!(app.view.settings.remote_status.contains("自动续传"));
    assert!(app.next_auto_sync_delay().is_some());
    let old = build_webdav_options(&app.settings, app.credentials.as_ref()).unwrap();
    assert_eq!(remote_key(&old), KEY);
    let old_ledger = load_remote_ledger(tmp.path(), &old);
    assert!(old_ledger.folders[&old.folder_url].pacing.resume_at > 0);
    app.view.settings.webdav_user = "other".into();
    act(&mut app, SettingsAction::SaveNow);
    app.set_webdav_transport(Box::new(cloud.clone()));
    app.maybe_trigger_auto_sync();
    assert!(app.next_auto_sync_delay().is_none());
    assert!(cloud.1.lock().unwrap().is_empty());
    seed(&cloud, "A", &workspace("B", 1));
    act(&mut app, SettingsAction::RunSyncNow);
    assert_eq!(app.view.visible_papers.len(), 1);
    let new = build_webdav_options(&app.settings, app.credentials.as_ref()).unwrap();
    assert_ne!(remote_key(&new), KEY);
    assert_eq!(load_remote_ledger(tmp.path(), &new).folders[&new.folder_url].pacing.resume_at, 0);
}

/// 仅接受旧版身份匹配的附件证明及限流台账。
#[test]
fn old_ledger_requires_matching_key() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    let mut app = open(tmp.path(), &cloud);
    let path = tmp.path().join("sync-asset-ledger.json");
    let old = json!({"version":1,"remoteKey":KEY,"assets":{"same.pdf":{"hash":"a".repeat(64),"size":123}}, "pacing":{"requests":[42],"resumeAt":99}});
    std::fs::write(path, serde_json::to_vec(&old).unwrap()).unwrap();
    let opts = build_webdav_options(&app.settings, app.credentials.as_ref()).unwrap();
    let ledger = load_remote_ledger(tmp.path(), &opts);
    assert_eq!(ledger.folders[&opts.folder_url].objects["same.pdf"].size, 123);
    assert_eq!(ledger.folders[&opts.folder_url].pacing.resume_at, 99);
    app.view.settings.webdav_user = "other".into();
    act(&mut app, SettingsAction::SaveNow);
    let opts = build_webdav_options(&app.settings, app.credentials.as_ref()).unwrap();
    assert!(load_remote_ledger(tmp.path(), &opts).folders.is_empty());
}

/// 旧版无身份基线不能导致远端缺项推断删除。
#[test]
fn unbound_base_and_switch_back_preserve_data() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    let mut app = uploaded(tmp.path(), &cloud);
    drop(app);
    let state = load_sync_state(tmp.path()).unwrap();
    litboard_sync::save_sync_base(tmp.path(), &state.workspace).unwrap();
    seed(&cloud, "B", &workspace("B", 1));
    app = open(tmp.path(), &cloud);
    app.view.settings.webdav_folder = "B".into();
    act(&mut app, SettingsAction::RunSyncNow);
    assert_eq!(remote(&cloud, "B"), Some(3));
    app.view.settings.webdav_folder = "A".into();
    act(&mut app, SettingsAction::RunSyncNow);
    assert!(app.view.sync_dialogs.remote_plan_open);
    assert_eq!(remote(&cloud, "A"), Some(2));
    app.view.sync_dialogs.allow_bulk_delete = true;
    act(&mut app, SettingsAction::ApplyRemotePlan);
    assert_eq!(remote(&cloud, "A"), Some(3));
    assert_eq!(app.view.visible_papers.len(), 3);
}

/// 更换地址但账号和目录相同时仍须确认。
#[test]
fn switch_address_requires_confirmation() {
    let tmp = tempfile::tempdir().unwrap();
    let a = Cloud::default();
    let b = Cloud::default();
    let mut app = uploaded(tmp.path(), &a);
    seed(&b, "A", &workspace("B", 1));
    app.set_webdav_transport(Box::new(b.clone()));
    app.view.settings.webdav_url = "https://other.example.test/dav/".into();
    act(&mut app, SettingsAction::RunSyncNow);
    assert!(app.view.sync_dialogs.remote_plan_open);
    assert!(app.view.sync_dialogs.bulk_delete_warning.as_deref().unwrap().contains("other.example.test"));
    assert_eq!((remote(&a, "A"), remote(&b, "A")), (Some(2), Some(1)));
    app.view.sync_dialogs.allow_bulk_delete = true;
    act(&mut app, SettingsAction::ApplyRemotePlan);
    assert_eq!((remote(&a, "A"), remote(&b, "A")), (Some(2), Some(3)));
    assert_eq!(app.view.visible_papers.len(), 3);
}

/// 同源旧 pins 经过重开仍保留本机分叉。
#[test]
fn legacy_pins_survive_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    drop(linked(tmp.path(), &cloud, 1));
    let state = load_sync_state(tmp.path()).unwrap();
    let mut svc = litboard_library::WorkspaceService::open(tmp.path(), tmp.path()).unwrap();
    let mut local = svc.workspace().clone();
    local.papers[0].title = "Local pinned".into();
    svc.replace_all(local).unwrap();
    let local = create_sync_envelope(svc.workspace());
    drop(svc);
    let raw = json!({"version":1,"remoteKey":KEY,"workspace":state.workspace,
        "pins":{"papers:A0":{"savedAt":1,"local":local.papers[0],"remote":state.workspace.papers[0]}}});
    std::fs::write(tmp.path().join("sync-base.json"), serde_json::to_vec(&raw).unwrap()).unwrap();
    let mut app = open(tmp.path(), &cloud);
    act(&mut app, SettingsAction::RunSyncNow);
    assert!(!app.view.sync_dialogs.remote_plan_open);
    assert_eq!(app.view.visible_papers[0].title, "Local pinned");
    let guard = cloud.0.lock().unwrap();
    let data: Value = serde_json::from_slice(&guard.files["/dav/A/litboard-library.json"].body).unwrap();
    assert_eq!(data["papers"][0]["title"], "A paper 0");
}

/// 损坏主库恢复后，较小副本不能自动删除云端。
#[test]
fn corruption_recovery_invalidates_deletions() {
    let tmp = tempfile::tempdir().unwrap();
    let backup = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    let app = linked(tmp.path(), &cloud, 3);
    drop(app);
    let src = litboard_library::WorkspaceService::open(tmp.path(), tmp.path()).unwrap();
    let mut smaller = src.workspace().clone();
    drop(src);
    smaller.papers.truncate(1);
    let mut svc = litboard_library::WorkspaceService::open(backup.path(), backup.path()).unwrap();
    svc.replace_all(smaller).unwrap();
    drop(svc);
    std::fs::copy(backup.path().join("litboard.sqlite"), tmp.path().join("litboard.sqlite.bak")).unwrap();
    std::fs::write(tmp.path().join("litboard.sqlite"), b"damaged-test-db").unwrap();
    let mut app = open(tmp.path(), &cloud);
    assert_eq!(app.view.visible_papers.len(), 1);
    assert!(load_sync_state(tmp.path()).unwrap().restored);
    act(&mut app, SettingsAction::RunSyncNow);
    assert_eq!(remote(&cloud, "A"), Some(3));
    if app.view.sync_dialogs.remote_plan_open {
        act(&mut app, SettingsAction::SetAllConflicts { use_local: false });
        act(&mut app, SettingsAction::ApplyRemotePlan);
    }
    assert_eq!(app.view.visible_papers.len(), 3);
}
