//! 隔离 AppState 镜像补传、清单回执及换端保护。
#![forbid(unsafe_code)]
#[path = "../../litboard-sync/tests/common/mod.rs"]
mod common;

use common::MockWebDav;
use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_platform::MemoryCredentialStore;
use litboard_sync::{CleanupManifest, SyncError, WebDavRequest, WebDavResponse, WebDavTransport, create_sync_envelope, ledger_store::load_sync_state};
use litboard_ui::{SettingsAction, UiAction};
use serde_json::json;
use std::{path::Path, sync::{Arc, Mutex}, time::Duration};

const BOOK: &str = "p1/book.pdf";
const LOCAL: &[u8] = b"correct PDF";
const FOREIGN: &[u8] = b"foreign PDF";

#[derive(Clone, Default)]
struct Cloud(Arc<Mutex<MockWebDav>>);
impl WebDavTransport for Cloud {
    /// 所有 WebDAV 请求留在内存桩中。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        assert!(req.url.starts_with("https://dav.example.test/"));
        self.0.lock().unwrap().execute(req)
    }
}

/// 创建本机含源文件和旧云名的文献库。
fn prepare(root: &Path, cloud: &Cloud) -> AppState {
    let path = root.join("book.pdf");
    std::fs::write(&path, LOCAL).unwrap();
    let ws: WorkspaceSnapshot = serde_json::from_value(json!({"papers":[{"id":"p1", "title":"Local", "updatedAt":200,
        "attachments":[{"kind":"pdf", "id":"a1", "fileName":"book.pdf", "path":path, "cloudName":BOOK}]}]})).unwrap();
    WorkspaceService::open(root, root).unwrap().replace_all(ws).unwrap();
    let mut app = AppState::open_library(root, root).unwrap();
    app.credentials = Box::new(MemoryCredentialStore::new());
    app.set_webdav_transport(Box::new(cloud.clone()));
    app.view.settings.webdav_url = "https://dav.example.test/dav/".into();
    app.view.settings.webdav_user = "fixture".into();
    app.view.settings.webdav_password_draft = "fixture-pass".into();
    app.view.settings.webdav_folder = "A".into();
    app.view.settings.webdav_pacing = "unlimited".into();
    app.view.settings.auto_sync = false;
    act(&mut app, SettingsAction::SaveNow);
    app
}

/// 模拟旧云端库与多余附件。
fn seed(cloud: &Cloud, folder: &str) {
    let ws: WorkspaceSnapshot = serde_json::from_value(json!({"papers":[{"id":"old", "title":"Old cloud", "updatedAt":100}]})).unwrap();
    let mut dav = cloud.0.lock().unwrap();
    dav.seed_file(&format!("/dav/{folder}/litboard-library.json"), serde_json::to_vec(&create_sync_envelope(&ws)).unwrap());
    dav.seed_file(&format!("/dav/{folder}/attachments/orphan.pdf"), b"orphan".to_vec());
}

/// 等待真实 AppState 后台动作结束。
fn act(app: &mut AppState, action: SettingsAction) {
    app.dispatch(UiAction::Settings(action));
    app.wait_for_background_jobs(Duration::from_secs(30));
    assert!(!app.view.settings.sync_running);
}

/// 显式确认整理预览并等待结果。
fn mirror(app: &mut AppState, archive: bool, expected_missing: &[&str]) {
    act(app, SettingsAction::PrepareRemoteMirror);
    assert!(app.view.sync_dialogs.remote_plan_open, "{}", app.view.settings.remote_status);
    assert_eq!(app.view.sync_dialogs.mirror_missing, expected_missing);
    app.view.sync_dialogs.mirror_confirm = true;
    app.view.sync_dialogs.mirror_cleanup = archive;
    act(app, SettingsAction::ApplyRemotePlan);
    assert!(!app.view.sync_dialogs.remote_plan_open);
}

/// 确认数据库、基线和云端登记同源一致。
fn assert_registered(root: &Path, cloud: &Cloud, folder: &str) -> String {
    let service = WorkspaceService::open(root, root).unwrap();
    let attachment = &service.workspace().papers[0].attachments[0];
    let state = load_sync_state(root).unwrap();
    let dav = cloud.0.lock().unwrap();
    let remote: litboard_sync::SyncEnvelope = serde_json::from_slice(&dav.files[&format!("/dav/{folder}/litboard-library.json")].body).unwrap();
    assert_eq!(state.workspace, remote.to_workspace());
    assert_eq!(remote.papers[0].attachments[0].cloud_name, attachment.cloud_name);
    assert_eq!(dav.files[&format!("/dav/{folder}/attachments/{}", attachment.cloud_name)].body, LOCAL);
    assert_eq!(attachment.cloud_hash.as_deref(), Some(litboard_sync::sha256_hex(LOCAL).as_str()));
    assert_eq!(std::fs::read(&attachment.path).unwrap(), LOCAL);
    attachment.cloud_name.clone()
}

/// 两种模式补传并回写，重复整理零写入。
#[test]
fn app_mirror_repairs_assets_and_persists_verified_baseline() {
    for archive in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let cloud = Cloud::default();
        seed(&cloud, "A");
        let mut app = prepare(tmp.path(), &cloud);
        mirror(&mut app, archive, &[BOOK]);
        assert!(app.view.sync_status.contains("云端整理完成"), "{}", app.view.sync_status);
        assert_eq!(assert_registered(tmp.path(), &cloud, "A"), BOOK);
        let put_count = {
            let dav = cloud.0.lock().unwrap();
            let manifest = dav.files.iter().find(|(name, _)| name.ends_with("manifest.json")).unwrap().1;
            let manifest: CleanupManifest = serde_json::from_slice(&manifest.body).unwrap();
            assert_eq!(manifest.library.papers[0].id.as_str(), "old");
            assert_eq!(!dav.files.contains_key("/dav/A/attachments/orphan.pdf"), archive);
            dav.etag_seq
        };
        mirror(&mut app, false, &[]);
        assert_eq!(cloud.0.lock().unwrap().etag_seq, put_count);
    }
}

/// 换端异内容另存，旧归档计划须重新确认。
#[test]
fn app_mirror_switch_preserves_foreign_file_and_defers_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    seed(&cloud, "A");
    let mut app = prepare(tmp.path(), &cloud);
    mirror(&mut app, false, &[BOOK]);
    seed(&cloud, "B");
    cloud.0.lock().unwrap().seed_file(&format!("/dav/B/attachments/{BOOK}"), FOREIGN.to_vec());
    app.view.settings.webdav_folder = "B".into();
    act(&mut app, SettingsAction::SaveNow);
    mirror(&mut app, true, &[]);
    assert!(app.view.sync_status.contains("归档未完成"), "{}", app.view.sync_status);
    assert!(app.view.sync_status.contains("重新预览"));
    assert_ne!(assert_registered(tmp.path(), &cloud, "B"), BOOK);
    let dav = cloud.0.lock().unwrap();
    assert_eq!(dav.files[&format!("/dav/B/attachments/{BOOK}")].body, FOREIGN);
    assert!(dav.files.contains_key("/dav/B/attachments/orphan.pdf"));
    assert_eq!(dav.move_count, 0);
}
