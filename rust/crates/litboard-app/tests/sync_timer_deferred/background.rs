//! 合成 WebDAV 暂停点验证并发保存、取消和自动续传。

use super::*;
use std::sync::mpsc::{self, Receiver, Sender};

struct Gate {
    server: Server,
    entered: Option<Sender<()>>,
    release: Receiver<()>,
}

impl WebDavTransport for Gate {
    /// 在首次网络请求等待主线程编辑。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        if let Some(entered) = self.entered.take() {
            entered.send(()).unwrap();
            self.release.recv_timeout(WAIT).unwrap();
        }
        self.server.execute(request)
    }
}

/// 为下一次同步请求安装可控暂停点。
fn gate(app: &mut AppState, server: &Server) -> (Receiver<()>, Sender<()>) {
    let (entered, wait) = mpsc::channel();
    let (resume, release) = mpsc::channel();
    app.set_webdav_transport(Box::new(Gate { server: server.clone(), entered: Some(entered), release }));
    (wait, resume)
}

/// 建立有本地附件的已同步文献，模拟另一设备修改评分。
fn reading_device(root: &std::path::Path, server: &Server) -> AppState {
    let mut app = device(root, server, false);
    sync(&mut app);
    let path = root.join("reading.pdf");
    let page = litboard_pdf_sys::SamplePageSpec::new(420., 520., &["Offline reading fixture."]);
    std::fs::write(&path, litboard_pdf_sys::build_sample_pdf("Reading", &[page], &[])).unwrap();
    app.dispatch(UiAction::AttachFilesToPaper {
        paper_id: app.view.visible_papers[0].id.clone(), paths: vec![path.to_string_lossy().into_owned()],
    });
    app.wait_for_background_jobs(WAIT);
    sync(&mut app);
    assert!(app.view.sync_status.contains("云同步完成"), "{}", app.view.sync_status);
    let mut cloud = cloud_envelope(server);
    cloud.papers[0].rating = 4;
    cloud.papers[0].updated_at += 100;
    let file = format!("{FOLDER}/litboard-library.json");
    server.0.lock().unwrap().dav.files.insert(file, (serde_json::to_vec(&cloud).unwrap(), "\"changed\"".into()));
    app
}

/// 从独立连接读取本地已提交的阅读时间。
fn saved_read_time(root: &std::path::Path) -> Option<i64> {
    let svc = litboard_library::WorkspaceService::open(&root.join("cfg"), &root.join("lib")).unwrap();
    svc.workspace().papers[0].last_read_at
}

/// 传输期间打开 PDF 不能拦截远端修改或丢掉阅读时间。
#[test]
fn reading_during_sync_preserves_timestamp_and_remote_edits() {
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let mut app = reading_device(root.path(), &server);
    let id = app.view.visible_papers[0].id.clone();
    assert_eq!(saved_read_time(root.path()), None);
    let (entered, release) = gate(&mut app, &server);
    act(&mut app, SettingsAction::RunSyncNow);
    entered.recv_timeout(WAIT).unwrap();
    app.dispatch(UiAction::OpenPaperReader(id));
    let read = saved_read_time(root.path()).expect("阅读时间已保存");
    release.send(()).unwrap();
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_status.contains("云同步完成"), "{}", app.view.sync_status);
    assert_eq!(app.view.visible_papers[0].rating, 4);
    assert_eq!(saved_read_time(root.path()), Some(read));
    sync(&mut app);
    assert_eq!(saved_read_time(root.path()), Some(read));
    assert_eq!(cloud_envelope(&server).papers[0].last_read_at, Some(read));
    assert!(app.next_auto_sync_delay().is_none());
}

/// 手动同步期间保存后重新核验并上传新值。
#[test]
fn concurrent_local_save_requeues_a_fresh_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let mut app = device(root.path(), &server, false);
    app.set_edit_debounce(Duration::from_millis(80));
    sync(&mut app);
    rate(&mut app, 2);
    assert!(app.next_auto_sync_delay().is_none());
    let writes = server.0.lock().unwrap().writes;
    let (entered, release) = gate(&mut app, &server);
    act(&mut app, SettingsAction::RunSyncNow);
    entered.recv_timeout(WAIT).unwrap();
    rate(&mut app, 4);
    release.send(()).unwrap();
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_status.contains("已重新排队"), "{}", app.view.sync_status);
    assert_eq!(app.view.visible_papers[0].rating, 4);
    assert_eq!(server.0.lock().unwrap().writes, writes);
    due(&mut app);
    app.wait_for_background_jobs(WAIT);
    assert_eq!(cloud_rating(&server), 4);
    assert!(app.next_auto_sync_delay().is_none());
}

/// 手动续办只重排一次。
#[test]
fn concurrent_manual_retry_is_bounded() {
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let mut app = device(root.path(), &server, false);
    app.set_edit_debounce(Duration::from_millis(80));
    sync(&mut app);
    let (entered, release) = gate(&mut app, &server);
    act(&mut app, SettingsAction::RunSyncNow);
    entered.recv_timeout(WAIT).unwrap();
    rate(&mut app, 2);
    release.send(()).unwrap();
    app.wait_for_background_jobs(WAIT);
    let (entered, release) = gate(&mut app, &server);
    due(&mut app);
    entered.recv_timeout(WAIT).unwrap();
    rate(&mut app, 3);
    release.send(()).unwrap();
    app.wait_for_background_jobs(WAIT);
    assert!(app.next_auto_sync_delay().is_none());
    assert_eq!(app.view.visible_papers[0].rating, 3);
    assert_eq!(cloud_rating(&server), 0);
}

/// 同步过程中关闭开关会停止自动任务。
#[test]
fn disabling_an_inflight_automatic_sync_cancels_writes() {
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let mut app = device(root.path(), &server, true);
    app.set_edit_debounce(Duration::from_millis(80));
    sync(&mut app);
    let writes = server.0.lock().unwrap().writes;
    let (entered, release) = gate(&mut app, &server);
    rate(&mut app, 2);
    due(&mut app);
    entered.recv_timeout(WAIT).unwrap();
    app.view.settings.auto_sync = false;
    act(&mut app, SettingsAction::SaveNow);
    release.send(()).unwrap();
    app.wait_for_background_jobs(WAIT);
    app.maybe_trigger_auto_sync();
    assert_eq!(server.0.lock().unwrap().writes, writes);
    assert!(app.view.sync_status.contains("取消"), "{}", app.view.sync_status);
    assert!(app.next_auto_sync_delay().is_none());
}

struct Limited;

impl WebDavTransport for Limited {
    /// 模拟服务端拒绝本轮立即请求。
    fn execute(&mut self, _: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        Ok(WebDavResponse { status: 429, headers: std::collections::BTreeMap::from([("retry-after".into(), "1".into())]), body: Vec::new() })
    }
}

/// 限流优先于继续编辑，停止会取消续传。
#[test]
fn stop_discards_edit_and_rate_limit_timers() {
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let mut app = device(root.path(), &server, true);
    app.set_edit_debounce(Duration::from_millis(80));
    sync(&mut app);
    let requests = server.0.lock().unwrap().requests;
    app.set_webdav_transport(Box::new(Limited));
    rate(&mut app, 2);
    due(&mut app);
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_dialogs.resume_pending);
    app.set_webdav_transport(Box::new(server.clone()));
    rate(&mut app, 4);
    app.maybe_trigger_auto_sync();
    assert_eq!(server.0.lock().unwrap().requests, requests);
    let delay = app.next_auto_sync_delay().unwrap();
    act(&mut app, SettingsAction::StopSync);
    assert!(!app.view.sync_dialogs.resume_pending);
    std::thread::sleep(delay + Duration::from_millis(20));
    app.maybe_trigger_auto_sync();
    assert_eq!(server.0.lock().unwrap().requests, requests);
    assert!(app.next_auto_sync_delay().unwrap() > Duration::from_secs(30));
}

/// 自动同步期间连续多次编辑静默顺延，不产生错误通知或假冲突。
#[test]
fn consecutive_edits_during_auto_sync_reschedule_quietly() {
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let mut app = device(root.path(), &server, true);
    app.set_edit_debounce(Duration::from_millis(80));
    sync(&mut app);
    for (first, next) in [(1, 2), (3, 4)] {
        let (entered, release) = gate(&mut app, &server);
        if first == 1 { rate(&mut app, first); }
        due(&mut app);
        entered.recv_timeout(WAIT).unwrap();
        rate(&mut app, next);
        release.send(()).unwrap();
        app.wait_for_background_jobs(WAIT);
        assert!(app.view.gov.issues.is_empty(), "{:?}", app.view.gov.issues);
        assert!(app.view.sync_status.contains("稍后自动同步"), "{}", app.view.sync_status);
    }
    app.set_webdav_transport(Box::new(server.clone()));
    due(&mut app);
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.gov.issues.is_empty(), "{:?}", app.view.gov.issues);
    assert_eq!(cloud_rating(&server), 4);
}
