//! 真实 AppState 与内存 WebDAV 的空库和身份保护回归。
#![forbid(unsafe_code)]
#[path = "../../litboard-sync/tests/common/mod.rs"]
mod common;
#[path = "sync_reset_guard/identity.rs"]
mod identity;

use common::MockWebDav;
use litboard_app::AppState;
use litboard_model::WorkspaceSnapshot;
use litboard_platform::MemoryCredentialStore;
use litboard_sync::{SyncError, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport, create_sync_envelope};
use litboard_ui::{SettingsAction, UiAction};
use serde_json::{Value, json};
use std::{path::Path, sync::{Arc, Mutex}, time::Duration};

const BIB: &str = "@article{x,title={Local X},year={2024}}\n@article{y,title={Local Y},year={2025}}";
const KEY: &str = "qa\nhttps://dav.example.test/dav/A/litboard-library.json";
const RESET: &str = "__litboard_local_empty_reset__";

#[derive(Clone, Default)]
struct Cloud(Arc<Mutex<MockWebDav>>, Arc<Mutex<Vec<WebDavMethod>>>);
impl WebDavTransport for Cloud {
    /// 只允许模拟域名，记录实际请求方法。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        assert!(request.url.starts_with("https://dav.example.test/") || request.url.starts_with("https://other.example.test/"));
        self.1.lock().unwrap().push(request.method);
        self.0.lock().unwrap().execute(request)
    }
}

/// 生成带固定标识的合成文献库。
fn workspace(folder: &str, n: usize) -> WorkspaceSnapshot {
    let papers: Vec<_> = (0..n).map(|i| json!({"id":format!("{folder}{i}"), "title":format!("{folder} paper {i}"), "year":2025})).collect();
    serde_json::from_value(json!({"papers":papers})).unwrap()
}

/// 写入独立模拟远端。
fn seed(cloud: &Cloud, target: &str, ws: &WorkspaceSnapshot) {
    cloud.0.lock().unwrap().seed_file(&format!("/dav/{target}/litboard-library.json"), serde_json::to_vec(&create_sync_envelope(ws)).unwrap());
}

/// 读取模拟远端的原始文献数量。
fn remote(cloud: &Cloud, folder: &str) -> Option<usize> {
    let guard = cloud.0.lock().unwrap();
    let file = guard.files.get(&format!("/dav/{folder}/litboard-library.json"))?;
    let data: Value = serde_json::from_slice(&file.body).unwrap();
    Some(data["papers"].as_array().unwrap().len())
}

/// 仅使用隔离库和内存凭据。
fn open(root: &Path, cloud: &Cloud) -> AppState {
    let mut app = AppState::open_library(root, root).unwrap();
    app.credentials = Box::new(MemoryCredentialStore::new());
    app.set_webdav_transport(Box::new(cloud.clone()));
    let view = &mut app.view.settings;
    view.webdav_url = "https://dav.example.test/dav/".into();
    view.webdav_user = "qa".into();
    view.webdav_password_draft = "offline-fixture".into();
    view.webdav_folder = "A".into();
    view.webdav_pacing = "unlimited".into();
    view.auto_sync = false;
    act(&mut app, SettingsAction::SaveNow);
    app
}

/// 通过实际动作执行并等待后台结果。
fn act(app: &mut AppState, action: SettingsAction) {
    app.dispatch(UiAction::Settings(action));
    wait(app);
}

/// 核对后台任务确实完成。
fn wait(app: &mut AppState) {
    app.wait_for_background_jobs(Duration::from_secs(30));
    assert!(!app.view.settings.sync_running);
}

/// 模拟真正的 JSON 备份确认恢复。
fn restore(app: &mut AppState, root: &Path, ws: &WorkspaceSnapshot) {
    let file = root.join("restore-fixture.json");
    std::fs::write(&file, serde_json::to_vec(ws).unwrap()).unwrap();
    app.import_local_files(&[file]);
    assert!(app.view.restore_json_prompt.is_some());
    app.dispatch(UiAction::ConfirmJsonRestore);
    assert_eq!(app.view.stats.total_active, ws.papers.iter().filter(|p| p.deleted_at.is_none()).count());
}

/// 通过同步拉取建立同源基线。
fn linked(root: &Path, cloud: &Cloud, n: usize) -> AppState {
    seed(cloud, "A", &workspace("A", n));
    let mut app = open(root, cloud);
    act(&mut app, SettingsAction::RunSyncNow);
    assert_eq!(app.view.visible_papers.len(), n);
    assert!(!app.view.sync_dialogs.remote_plan_open);
    app
}

/// 首次上传必须经过明确确认。
fn uploaded(root: &Path, cloud: &Cloud) -> AppState {
    let mut app = open(root, cloud);
    app.dispatch(UiAction::SubmitPasteBibtex(BIB.into()));
    act(&mut app, SettingsAction::RunSyncNow);
    assert!(app.view.sync_dialogs.remote_plan_open);
    app.view.sync_dialogs.allow_bulk_delete = true;
    act(&mut app, SettingsAction::ApplyRemotePlan);
    assert_eq!(remote(cloud, "A"), Some(2));
    app
}

/// 空库决议必须显式选择，禁止跳过。
fn choose_reset(app: &mut AppState, local: bool) {
    assert!(app.view.sync_dialogs.remote_plan_open);
    assert!(app.view.sync_dialogs.conflicts.iter().any(|c| c.conflict_id == RESET));
    act(app, SettingsAction::SetConflictSkip { conflict_id: RESET.into() });
    assert!(!app.view.sync_dialogs.skipped_ids.contains(RESET));
    act(app, SettingsAction::SetConflictChoice { conflict_id: RESET.into(), use_local: local });
    app.view.sync_dialogs.allow_bulk_delete = true;
    act(app, SettingsAction::ApplyRemotePlan);
}

/// 1/2/3 篇空备份恢复后均暂停，自动与手动决议恢复。
#[test]
fn reset_after_json_restore_pauses_and_recovers() {
    for n in 1..=3 {
        let tmp = tempfile::tempdir().unwrap();
        let cloud = Cloud::default();
        let mut app = linked(tmp.path(), &cloud, n);
        restore(&mut app, tmp.path(), &workspace("empty", 0));
        drop(app);
        let mut app = open(tmp.path(), &cloud);
        if n == 2 {
            app.view.settings.auto_sync = true;
            act(&mut app, SettingsAction::SaveNow);
            app.set_auto_sync_interval(Duration::ZERO);
            app.maybe_trigger_auto_sync();
            wait(&mut app);
        } else { act(&mut app, SettingsAction::RunSyncNow); }
        assert_eq!(remote(&cloud, "A"), Some(n));
        choose_reset(&mut app, false);
        assert_eq!(remote(&cloud, "A"), Some(n));
        assert_eq!(app.view.visible_papers.len(), n);
    }
}

/// 同时消失时从已知基线恢复，清空必须明确决议。
#[test]
fn both_empty_and_explicit_clear() {
    for (clear, missing) in [(false, false), (false, true), (true, false)] {
        let tmp = tempfile::tempdir().unwrap();
        let cloud = Cloud::default();
        let mut app = linked(tmp.path(), &cloud, 2);
        restore(&mut app, tmp.path(), &workspace("empty", 0));
        if missing {
            cloud.0.lock().unwrap().files.remove("/dav/A/litboard-library.json");
        } else if !clear { seed(&cloud, "A", &workspace("empty", 0)); }
        act(&mut app, SettingsAction::RunSyncNow);
        assert!(app.view.sync_dialogs.remote_plan_open);
        if clear {
            act(&mut app, SettingsAction::SetAllConflicts { use_local: true });
            act(&mut app, SettingsAction::ResolveAllUnresolved { use_local: true });
            assert!(app.view.sync_dialogs.conflicts.iter().find(|c| c.conflict_id == RESET).unwrap().choice_local.is_none());
            app.view.sync_dialogs.allow_bulk_delete = true;
            act(&mut app, SettingsAction::ApplyRemotePlan);
            assert_eq!(remote(&cloud, "A"), Some(2));
            assert!(app.view.settings.remote_status.contains("空库保护"));
            act(&mut app, SettingsAction::RunSyncNow);
        }
        choose_reset(&mut app, clear);
        let n = if clear { 0 } else { 2 };
        assert_eq!(remote(&cloud, "A"), Some(n));
        assert_eq!(app.view.visible_papers.len(), n);
    }
}

/// 缩小的非空备份不会传播删除。
#[test]
fn partial_restore_does_not_delete_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    let mut app = linked(tmp.path(), &cloud, 3);
    let svc = litboard_library::WorkspaceService::open(tmp.path(), tmp.path()).unwrap();
    let mut smaller = svc.workspace().clone();
    drop(svc);
    smaller.papers.truncate(1);
    restore(&mut app, tmp.path(), &smaller);
    act(&mut app, SettingsAction::RunSyncNow);
    assert_eq!(remote(&cloud, "A"), Some(3));
    if app.view.sync_dialogs.remote_plan_open {
        act(&mut app, SettingsAction::SetAllConflicts { use_local: false });
        act(&mut app, SettingsAction::ApplyRemotePlan);
    }
    assert_eq!(app.view.visible_papers.len(), 3, "{}", app.view.settings.remote_status);
}

/// 缺库恢复只有读请求，不创建云端对象。
#[test]
fn restore_missing_remote_rejects_without_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    let mut app = open(tmp.path(), &cloud);
    app.dispatch(UiAction::SubmitPasteBibtex(BIB.into()));
    act(&mut app, SettingsAction::PrepareRemoteRestore);
    assert!(app.view.settings.remote_status.contains("未找到云端库文件"));
    assert!(!app.view.sync_dialogs.remote_plan_open);
    act(&mut app, SettingsAction::ApplyRemotePlan);
    assert_eq!(remote(&cloud, "A"), None);
    assert_eq!(app.view.visible_papers.len(), 2);
    assert!(cloud.1.lock().unwrap().iter().all(|m| matches!(m, WebDavMethod::Get | WebDavMethod::Head | WebDavMethod::Propfind)));
}

/// 首传 A 后切换到已有 B，重开后保留双地数据。
#[test]
fn switch_folder_after_upload() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    let mut app = uploaded(tmp.path(), &cloud);
    seed(&cloud, "B", &workspace("B", 1));
    cloud.1.lock().unwrap().clear();
    app.view.settings.webdav_folder = "B".into();
    act(&mut app, SettingsAction::RunSyncNow);
    assert!(app.view.sync_dialogs.remote_plan_open);
    let warning = app.view.sync_dialogs.bulk_delete_warning.as_deref().unwrap();
    assert!(warning.contains("/dav/B/") && warning.contains("本机 2 篇") && warning.contains("云端 1 篇"));
    assert_eq!(remote(&cloud, "B"), Some(1));
    assert_eq!(app.view.visible_papers.len(), 2);
    app.view.sync_dialogs.remote_plan_open = false;
    app.view.sync_dialogs.allow_bulk_delete = true;
    act(&mut app, SettingsAction::ApplyRemotePlan);
    assert!(cloud.1.lock().unwrap().iter().all(|m| matches!(m, WebDavMethod::Get | WebDavMethod::Head | WebDavMethod::Propfind)));
    drop(app);
    let mut app = open(tmp.path(), &cloud);
    app.view.settings.webdav_folder = "B".into();
    act(&mut app, SettingsAction::RunSyncNow);
    assert!(app.view.sync_dialogs.remote_plan_open);
    app.view.sync_dialogs.allow_bulk_delete = true;
    act(&mut app, SettingsAction::ApplyRemotePlan);
    assert_eq!((remote(&cloud, "A"), remote(&cloud, "B")), (Some(2), Some(3)));
    drop(app);
    assert_eq!(AppState::open_library(tmp.path(), tmp.path()).unwrap().view.visible_papers.len(), 3);
}

/// 同地址更换账号也必须废弃旧预览与基线。
#[test]
fn switch_account_invalidates_preview() {
    let tmp = tempfile::tempdir().unwrap();
    let a = Cloud::default();
    let b = Cloud::default();
    let mut app = uploaded(tmp.path(), &a);
    act(&mut app, SettingsAction::PrepareRemoteMerge);
    assert!(app.view.sync_dialogs.remote_plan_open);
    seed(&b, "A", &workspace("B", 1));
    app.set_webdav_transport(Box::new(b.clone()));
    app.view.settings.webdav_user = "other".into();
    app.view.sync_dialogs.allow_bulk_delete = true;
    act(&mut app, SettingsAction::ApplyRemotePlan);
    assert!(app.view.sync_dialogs.plan_status.contains("已变化"));
    assert!(b.1.lock().unwrap().is_empty());
    act(&mut app, SettingsAction::RunSyncNow);
    assert!(app.view.sync_dialogs.remote_plan_open);
    assert!(app.view.sync_dialogs.bulk_delete_warning.as_deref().unwrap().contains("账号 other"));
    assert_eq!((remote(&a, "A"), remote(&b, "A")), (Some(2), Some(1)));
    app.view.sync_dialogs.allow_bulk_delete = true;
    act(&mut app, SettingsAction::ApplyRemotePlan);
    assert_eq!((remote(&a, "A"), remote(&b, "A")), (Some(2), Some(3)));
    assert_eq!(app.view.visible_papers.len(), 3);
}

/// 匹配的旧 remoteKey 会保留基线保护及旧台账。
#[test]
fn legacy_target_and_tombstones() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Cloud::default();
    let mut old = workspace("A", 1);
    old.papers[0].deleted_at = Some(100);
    seed(&cloud, "A", &old);
    std::fs::write(tmp.path().join("sync-base.json"), serde_json::to_vec(&json!({"version":1,"remoteKey":KEY,"workspace":old,"pins":{}})).unwrap()).unwrap();
    let mut app = open(tmp.path(), &cloud);
    act(&mut app, SettingsAction::RunSyncNow);
    assert_eq!(remote(&cloud, "A"), Some(1));
    choose_reset(&mut app, false);
    assert_eq!(remote(&cloud, "A"), Some(1));
}
