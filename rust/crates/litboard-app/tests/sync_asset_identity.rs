//! AppState 换端确认后核对同名附件的真实云端字节。
#![forbid(unsafe_code)]
#[path = "../../litboard-sync/tests/common/mod.rs"]
mod common;

use common::MockWebDav;
use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_platform::MemoryCredentialStore;
use litboard_sync::{SyncError, WebDavRequest, WebDavResponse, WebDavTransport, create_sync_envelope};
use litboard_ui::{SettingsAction, UiAction};
use serde_json::{Value, json};
use std::{path::Path, sync::{Arc, Mutex}, time::Duration};

#[derive(Clone, Default)]
struct Cloud(Arc<Mutex<MockWebDav>>);

impl WebDavTransport for Cloud {
    /// 所有同步请求使用内存模拟器。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        assert!(req.url.starts_with("https://dav.example.test/"));
        self.0.lock().unwrap().execute(req)
    }
}

/// 建立带有效 PDF 的临时库。
fn prepare(root: &Path) -> Vec<u8> {
    let pdf = root.join("paper.pdf");
    let page = SamplePageSpec::new(300., 480., &["Paper A"]);
    let data = build_sample_pdf("Sample", &[page], &[]);
    std::fs::write(&pdf, &data).unwrap();
    let ws = serde_json::from_value(json!({"papers":[{"id":"local", "title":"Local", "year":2025,
        "updatedAt":100, "attachments":[{"id":"att", "path":pdf, "kind":"pdf", "fileName":"paper.pdf"}]}]})).unwrap();
    WorkspaceService::open(root, root).unwrap().replace_all(ws).unwrap();
    data
}

/// 通过真实设置使用隔离数据与内存认证。
fn open(root: &Path, cloud: &Cloud) -> AppState {
    let mut app = AppState::open_library(root, root).unwrap();
    app.credentials = Box::new(MemoryCredentialStore::new());
    app.set_webdav_transport(Box::new(cloud.clone()));
    let view = &mut app.view.settings;
    view.webdav_url = "https://dav.example.test/dav/".into();
    view.webdav_user = "fixture".into();
    view.webdav_password_draft = "fixture-pass".into();
    view.webdav_folder = "A".into();
    view.webdav_pacing = "unlimited".into();
    view.auto_sync = false;
    act(&mut app, SettingsAction::SaveNow);
    app
}

/// 等待设置动作的后台同步结果。
fn act(app: &mut AppState, action: SettingsAction) {
    app.dispatch(UiAction::Settings(action));
    app.wait_for_background_jobs(Duration::from_secs(30));
    assert!(!app.view.settings.sync_running);
}

/// 从真实云端库读取本机题录的附件名。
fn cloud_name(dav: &MockWebDav, folder: &str) -> String {
    let file = &dav.files[&format!("/dav/{folder}/litboard-library.json")];
    let ws: Value = serde_json::from_slice(&file.body).unwrap();
    let row = ws["papers"].as_array().unwrap().iter().find(|p| p["id"] == "local").unwrap();
    row["attachments"][0]["cloudName"].as_str().unwrap().to_owned()
}

/// 模拟新端已有文献及同名附件。
fn seed_b(cloud: &Cloud, name: &str, bytes: Vec<u8>) {
    let ws: WorkspaceSnapshot = serde_json::from_value(json!({"papers":[{"id":"other", "title":"Other", "year":2025}]})).unwrap();
    let mut dav = cloud.0.lock().unwrap();
    dav.seed_file("/dav/B/litboard-library.json", serde_json::to_vec(&create_sync_envelope(&ws)).unwrap());
    dav.seed_file(&format!("/dav/B/attachments/{name}"), bytes);
}

/// 首次上传及换端都需用户确认。
fn confirm_sync(app: &mut AppState) {
    act(app, SettingsAction::RunSyncNow);
    assert!(app.view.sync_dialogs.remote_plan_open, "{}", app.view.settings.remote_status);
    app.view.sync_dialogs.allow_bulk_delete = true;
    act(app, SettingsAction::ApplyRemotePlan);
    assert!(app.view.sync_status.contains("云同步完成"), "{}", app.view.settings.remote_status);
}

/// 同内容复用，异内容另存且保留原对象。
#[test]
fn app_switch_preserves_attachment_content() {
    for same in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let primary = prepare(tmp.path());
        let cloud = Cloud::default();
        let mut app = open(tmp.path(), &cloud);
        confirm_sync(&mut app);
        let old = cloud_name(&cloud.0.lock().unwrap(), "A");
        let mut prior = primary.clone();
        if !same { prior[20] ^= 1; }
        seed_b(&cloud, &old, prior.clone());
        app.view.settings.webdav_folder = "B".into();
        act(&mut app, SettingsAction::SaveNow);
        confirm_sync(&mut app);
        let dav = cloud.0.lock().unwrap();
        let new = cloud_name(&dav, "B");
        assert_eq!(new == old, same);
        assert_eq!(dav.files[&format!("/dav/B/attachments/{old}")].body, prior);
        assert_eq!(dav.files[&format!("/dav/B/attachments/{new}")].body, primary);
        assert_eq!(app.view.visible_papers.len(), 2);
    }
}
