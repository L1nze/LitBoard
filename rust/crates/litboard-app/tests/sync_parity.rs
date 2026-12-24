//! 隔离验证桌面同步续传和 Zotero 预览的实际动作。
#![forbid(unsafe_code)]
#[allow(dead_code)]
mod common;

use common::{MockWebDavServer, create_sample_zotero_sqlite};
use litboard_app::AppState;
use litboard_model::WorkspaceSnapshot;
use litboard_sync::{SyncError, WebDavRequest, WebDavResponse, WebDavTransport};
use litboard_ui::{SettingsAction, UiAction};
use std::collections::BTreeMap;
use std::time::Duration;

const FOLDER: &str = "https://dav.example.com/dav/LitBoard";
const WAIT: Duration = Duration::from_secs(5);

/// 向应用派发指定的设置页动作。
fn dispatch(app: &mut AppState, action: SettingsAction) {
    app.dispatch(UiAction::Settings(action));
}

/// 写入模拟WebDAV参数及指定自动同步开关。
fn configure(app: &mut AppState, auto: bool) {
    app.view.settings.webdav_url = "https://dav.example.com/dav/".into();
    app.view.settings.webdav_user = "mock".into();
    app.view.settings.webdav_password_draft = "offline".into();
    app.view.settings.webdav_folder = "LitBoard".into();
    app.view.settings.auto_sync = auto;
    dispatch(app, SettingsAction::SaveNow);
}

struct PauseOnce(Option<MockWebDavServer>);
impl WebDavTransport for PauseOnce {
    /// 模拟首次同步请求限流并确保暂停期间无后续请求。
    fn execute(&mut self, _: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        assert!(self.0.take().is_some(), "限流后不应继续请求");
        Ok(WebDavResponse { status: 503, headers: BTreeMap::from([("retry-after".into(), "1".into())]), body: Vec::new() })
    }
}

/// 验证手动同步限流后即使关闭定期同步仍自动续传。
#[test]
fn manual_rate_limit_resumes_even_without_periodic_sync() {
    let root = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(&root.path().join("cfg"), &root.path().join("lib")).unwrap();
    configure(&mut app, false);
    let remote: WorkspaceSnapshot = serde_json::from_value(serde_json::json!({})).unwrap();
    let server = MockWebDavServer::with_remote(FOLDER, &remote, &[]);
    app.set_webdav_transport(Box::new(PauseOnce(Some(server))));
    dispatch(&mut app, SettingsAction::RunSyncNow);
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_status.contains("自动续传"), "{}", app.view.sync_status);
    app.maybe_trigger_auto_sync();
    assert!(!app.view.settings.sync_running);
    let delay = app.next_auto_sync_delay().unwrap();
    app.set_webdav_transport(Box::new(MockWebDavServer::with_remote(FOLDER, &remote, &[])));
    std::thread::sleep(delay + Duration::from_millis(50));
    app.maybe_trigger_auto_sync();
    assert!(app.view.settings.sync_running);
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_status.contains("云同步完成"), "{}", app.view.sync_status);
    assert!(app.next_auto_sync_delay().is_none());
}

/// 验证取消Zotero预览或修改源目录后须重新扫描。
#[test]
fn zotero_cancel_and_source_change_require_a_fresh_preview() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a");
    let b = root.path().join("b");
    create_sample_zotero_sqlite(&a);
    create_sample_zotero_sqlite(&b);
    let mut app = AppState::open_library(&root.path().join("cfg"), &root.path().join("lib")).unwrap();
    app.view.settings.zotero_dir = a.to_string_lossy().into_owned();
    let confirm = || SettingsAction::ConfirmZoteroImport { import_tags: true, import_folders: true, import_notes: true };
    dispatch(&mut app, SettingsAction::ScanZoteroPreview);
    assert!(app.view.settings.zotero_preview.is_some());
    dispatch(&mut app, SettingsAction::CancelZoteroPreview);
    dispatch(&mut app, confirm());
    assert!(app.view.visible_papers.is_empty());
    dispatch(&mut app, SettingsAction::ScanZoteroPreview);
    app.view.settings.zotero_dir = b.to_string_lossy().into_owned();
    dispatch(&mut app, confirm());
    assert!(app.view.visible_papers.is_empty());
    assert!(app.view.settings.zotero_status.contains("重新扫描"));
    dispatch(&mut app, SettingsAction::ScanZoteroPreview);
    dispatch(&mut app, confirm());
    assert_eq!(app.view.visible_papers.len(), 1);
}

/// 验证定期同步打开含元数据的冲突方案且保留本地修改。
#[test]
fn periodic_sync_opens_conflict_plan_with_metadata() {
    let root = tempfile::tempdir().unwrap();
    let (cfg, lib) = (root.path().join("cfg"), root.path().join("lib"));
    let workspace = |title: &str, stamp: i64| -> WorkspaceSnapshot {
        serde_json::from_value(serde_json::json!({"papers":[{"id":"p1","title":title,"updatedAt":stamp}]})).unwrap()
    };
    let base = workspace("Original", 1);
    let local = workspace("Local edit", 2);
    let remote = workspace("Cloud edit", 3);
    let mut svc = litboard_library::WorkspaceService::open(&cfg, &lib).unwrap();
    svc.replace_all(local).unwrap();
    drop(svc);
    litboard_sync::save_sync_base(&cfg, &base).unwrap();
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    configure(&mut app, true);
    app.set_webdav_transport(Box::new(MockWebDavServer::with_remote(FOLDER, &remote, &[])));
    app.set_auto_sync_interval(Duration::ZERO);
    app.maybe_trigger_auto_sync();
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_dialogs.remote_plan_open);
    assert!(!app.view.sync_dialogs.conflicts.is_empty());
    assert!(!app.view.sync_dialogs.item_meta.is_empty());
    app.maybe_trigger_auto_sync();
    assert!(!app.view.settings.sync_running);
    assert_eq!(app.view.visible_papers[0].title, "Local edit");
}

/// 验证Zotero重复导入后重开仍保留目录层级及文献归属。
#[test]
fn zotero_collections_keep_parent_and_membership_after_restart() {
    let root = tempfile::tempdir().unwrap();
    let (cfg, lib, dir) = (root.path().join("cfg"), root.path().join("lib"), root.path().join("zotero"));
    let sqlite = create_sample_zotero_sqlite(&dir);
    rusqlite::Connection::open(sqlite).unwrap().execute_batch(
        "CREATE TABLE collections (collectionID INTEGER PRIMARY KEY, collectionName TEXT, parentCollectionID INTEGER, key TEXT);
         CREATE TABLE collectionItems (collectionID INTEGER, itemID INTEGER);
         INSERT INTO collections VALUES (1,'Parent',NULL,'PAR1'),(2,'Child',1,'CHD1');
         INSERT INTO collectionItems VALUES (2,10);"
    ).unwrap();
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    app.view.settings.zotero_dir = dir.to_string_lossy().into_owned();
    for _ in 0..2 {
        dispatch(&mut app, SettingsAction::ScanZoteroPreview);
        dispatch(&mut app, SettingsAction::ConfirmZoteroImport { import_tags: true, import_folders: true, import_notes: true });
    }
    drop(app);
    let svc = litboard_library::WorkspaceService::open(&cfg, &lib).unwrap();
    let ws = svc.workspace();
    assert_eq!(ws.folders.len(), 2);
    let parent = ws.folders.iter().find(|f| f.name == "Parent").unwrap();
    let child = ws.folders.iter().find(|f| f.name == "Child").unwrap();
    assert_eq!(child.parent_id, parent.id);
    assert_eq!(ws.papers[0].folder_ids, vec![child.id.clone()]);
}
