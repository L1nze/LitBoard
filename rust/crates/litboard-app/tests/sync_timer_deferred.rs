//! 真实临时文献库的编辑防抖和跳过冲突续办回归。

#[allow(dead_code)]
mod common;
#[path = "sync_timer_deferred/background.rs"]
mod background;
use common::MockWebDavServer;
use litboard_app::AppState;
use litboard_model::WorkspaceSnapshot;
use litboard_sync::{SyncError, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport};
use litboard_ui::{SettingsAction, UiAction};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FOLDER: &str = "https://dav.example.com/dav/LitBoard";
const WAIT: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct Server(Arc<Mutex<RecordedDav>>);

struct RecordedDav {
    dav: MockWebDavServer,
    requests: usize,
    writes: usize,
}

impl WebDavTransport for Server {
    /// 统计库文件写入并模拟强版本校验。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        let mut shared = self.0.lock().unwrap();
        shared.requests += 1;
        if req.method == WebDavMethod::Put && req.url == format!("{FOLDER}/litboard-library.json") {
            shared.writes += 1;
        }
        shared.dav.execute(req)
    }
}

/// 初始化共享离线服务器。
fn server() -> Server {
    server_for(serde_json::json!({"papers":[{"id":"p1","title":"Original","updatedAt":1}]}))
}

/// 用指定合成快照初始化离线服务器。
fn server_for(value: serde_json::Value) -> Server {
    let ws: WorkspaceSnapshot = serde_json::from_value(value).unwrap();
    Server(Arc::new(Mutex::new(RecordedDav { dav: MockWebDavServer::with_remote(FOLDER, &ws, &[]), requests: 0, writes: 0 })))
}

/// 打开设备并保存合成账号设置。
fn device(root: &std::path::Path, server: &Server, auto: bool) -> AppState {
    let mut app = AppState::open_library(&root.join("cfg"), &root.join("lib")).unwrap();
    app.set_webdav_transport(Box::new(server.clone()));
    app.view.settings.webdav_url = "https://dav.example.com/dav/".into();
    app.view.settings.webdav_user = "mock".into();
    app.view.settings.webdav_password_draft = "offline".into();
    app.view.settings.webdav_pacing = "unlimited".into();
    app.view.settings.auto_sync = auto;
    act(&mut app, SettingsAction::SaveNow);
    app
}

/// 执行设置动作。
fn act(app: &mut AppState, action: SettingsAction) {
    app.dispatch(UiAction::Settings(action));
}

/// 运行同步并等待后台处理。
fn sync(app: &mut AppState) {
    act(app, SettingsAction::RunSyncNow);
    app.wait_for_background_jobs(WAIT);
}

/// 保存实际数据库评分。
fn rate(app: &mut AppState, rating: u8) {
    let id = app.view.visible_papers[0].id.clone();
    app.dispatch(UiAction::SetPaperRating(id, rating));
}

/// 编辑防抖合并请求且同步结果不触发自身。
#[test]
fn edits_debounce_and_do_not_reschedule_sync() {
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let mut app = device(root.path(), &server, true);
    sync(&mut app);
    let writes = server.0.lock().unwrap().writes;
    rate(&mut app, 2);
    app.maybe_trigger_auto_sync();
    rate(&mut app, 4);
    app.maybe_trigger_auto_sync();
    assert!(!app.view.settings.sync_running);
    let default_delay = app.next_auto_sync_delay().unwrap();
    assert!(default_delay > Duration::from_secs(3) && default_delay <= Duration::from_secs(5), "{default_delay:?}");
    app.set_edit_debounce(Duration::from_millis(80));
    rate(&mut app, 5);
    app.maybe_trigger_auto_sync();
    due(&mut app);
    assert!(app.view.settings.sync_running);
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_status.contains("云同步完成"), "{}", app.view.sync_status);
    assert_eq!(server.0.lock().unwrap().writes, writes + 1);
    assert!(app.next_auto_sync_delay().unwrap() > Duration::from_secs(30));
}

/// 唤醒到期的防抖或限流续传计时器。
fn due(app: &mut AppState) {
    let delay = app.next_auto_sync_delay().unwrap();
    assert!(delay < Duration::from_secs(3), "{delay:?}");
    std::thread::sleep(delay + Duration::from_millis(10));
    app.maybe_trigger_auto_sync();
}

/// 跳过当前评分冲突并检查持久化回执。
fn skip_rating(app: &mut AppState) -> String {
    let id = app.view.sync_dialogs.conflicts.iter().find(|c| c.field == "rating").unwrap().conflict_id.clone();
    act(app, SettingsAction::SetConflictSkip { conflict_id: id.clone() });
    act(app, SettingsAction::ApplyRemotePlan);
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_status.contains("待处理冲突 1 项"), "{}", app.view.sync_status);
    id
}

/// 构造两端评分分歧并暂存冲突。
fn seed_skipped(root: &std::path::Path, server: &Server) -> (AppState, AppState, String) {
    let mut local = device(&root.join("a"), server, false);
    let mut other = device(&root.join("b"), server, false);
    sync(&mut local);
    sync(&mut other);
    rate(&mut local, 2);
    rate(&mut other, 4);
    sync(&mut other);
    sync(&mut local);
    let id = skip_rating(&mut local);
    assert_eq!(local.view.visible_papers[0].rating, 2);
    assert_eq!(cloud_rating(server), 4);
    (local, other, id)
}

/// 从合成 WebDAV 读取云端原值。
fn cloud_rating(server: &Server) -> i64 {
    cloud_envelope(server).papers[0].rating
}

/// 读取合成云端工作区信封。
fn cloud_envelope(server: &Server) -> litboard_sync::SyncEnvelope {
    let state = server.0.lock().unwrap();
    let (bytes, _) = &state.dav.files[&format!("{FOLDER}/litboard-library.json")];
    litboard_sync::parse_sync_envelope(std::str::from_utf8(bytes).unwrap()).unwrap()
}

/// 重启后可采用云端版本并移除待办。
#[test]
fn skipped_conflict_reappears_after_restart() {
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let (local, _, id) = seed_skipped(root.path(), &server);
    drop(local);
    let mut local = device(&root.path().join("a"), &server, false);
    act(&mut local, SettingsAction::PrepareRemoteMerge);
    local.wait_for_background_jobs(WAIT);
    assert!(local.view.sync_dialogs.conflicts.iter().any(|c| c.conflict_id == id));
    act(&mut local, SettingsAction::SetConflictChoice { conflict_id: id, use_local: false });
    act(&mut local, SettingsAction::ApplyRemotePlan);
    local.wait_for_background_jobs(WAIT);
    assert_eq!(local.view.visible_papers[0].rating, 4);
    sync(&mut local);
    assert!(!local.view.sync_dialogs.remote_plan_open);
    assert!(!local.view.sync_status.contains("待处理冲突"));
}

/// 换端后隐藏旧待办，切回时仍能查看。
#[test]
fn skipped_conflicts_are_bound_to_the_original_account() {
    let root = tempfile::tempdir().unwrap();
    let original = server();
    let (mut app, _, id) = seed_skipped(root.path(), &original);
    let local = litboard_library::WorkspaceService::open(&root.path().join("a/cfg"), &root.path().join("a/lib")).unwrap();
    let other = server_for(serde_json::to_value(local.workspace()).unwrap());
    drop(local);
    app.set_webdav_transport(Box::new(other));
    app.view.settings.webdav_user = "other".into();
    act(&mut app, SettingsAction::SaveNow);
    assert!(app.view.sync_dialogs.conflicts.is_empty());
    act(&mut app, SettingsAction::PrepareRemoteMerge);
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_dialogs.bulk_delete_warning.as_ref().unwrap().contains("目标已更换"));
    assert!(app.view.sync_dialogs.conflicts.is_empty(), "{:?}", app.view.sync_dialogs.conflicts);
    app.set_webdav_transport(Box::new(original));
    app.view.settings.webdav_user = "mock".into();
    act(&mut app, SettingsAction::SaveNow);
    act(&mut app, SettingsAction::PrepareRemoteMerge);
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_dialogs.conflicts.iter().any(|c| c.conflict_id == id));
}

/// 模拟另一设备已移除指定文献。
fn remove_from_cloud(server: &Server, id: &str) {
    let mut state = server.0.lock().unwrap();
    let (bytes, etag) = state.dav.files.get_mut(&format!("{FOLDER}/litboard-library.json")).unwrap();
    let mut envelope = litboard_sync::parse_sync_envelope(std::str::from_utf8(bytes).unwrap()).unwrap();
    envelope.papers.retain(|paper| paper.id.as_str() != id);
    *bytes = serde_json::to_vec(&envelope).unwrap();
    *etag = "\"removed\"".into();
}

/// 云端缺失的冲突可跳过且不会补写条目。
#[test]
fn skipping_a_remote_deletion_does_not_recreate_it() {
    let root = tempfile::tempdir().unwrap();
    let server = server_for(serde_json::json!({"papers":[{"id":"p1","title":"Original"},{"id":"anchor","title":"Anchor"}]}));
    let mut app = device(root.path(), &server, false);
    sync(&mut app);
    let paper = app.view.visible_papers.iter().find(|p| p.id.as_str() == "p1").unwrap().id.clone();
    app.dispatch(UiAction::SetPaperRating(paper.clone(), 3));
    remove_from_cloud(&server, "p1");
    sync(&mut app);
    let id = app.view.sync_dialogs.conflicts.iter().find(|c| c.entity_id == "p1").unwrap().conflict_id.clone();
    act(&mut app, SettingsAction::SetConflictSkip { conflict_id: id.clone() });
    act(&mut app, SettingsAction::ApplyRemotePlan);
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_status.contains("待处理冲突 1 项"), "{}", app.view.sync_status);
    assert!(cloud_envelope(&server).papers.iter().all(|p| p.id != paper));
    assert!(app.view.visible_papers.iter().any(|p| p.id == paper));
    sync(&mut app);
    assert!(app.view.sync_dialogs.conflicts.iter().any(|c| c.conflict_id == id));
    act(&mut app, SettingsAction::SetConflictChoice { conflict_id: id, use_local: false });
    act(&mut app, SettingsAction::ApplyRemotePlan);
    app.wait_for_background_jobs(WAIT);
    assert!(!app.view.visible_papers.iter().any(|p| p.id == paper));
}

/// 原状自动核对安静，任一设备再改即出现待办。
#[test]
fn changed_sides_reopen_skips_without_auto_decisions() {
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let (mut local, mut other, id) = seed_skipped(root.path(), &server);
    local.view.settings.auto_sync = true;
    act(&mut local, SettingsAction::SaveNow);
    local.set_edit_debounce(Duration::from_millis(80));
    local.set_auto_sync_interval(Duration::ZERO);
    let writes = server.0.lock().unwrap().writes;
    local.maybe_trigger_auto_sync();
    local.wait_for_background_jobs(WAIT);
    assert!(!local.view.sync_dialogs.remote_plan_open);
    assert_eq!(server.0.lock().unwrap().writes, writes);
    rate(&mut other, 5);
    sync(&mut other);
    local.maybe_trigger_auto_sync();
    local.wait_for_background_jobs(WAIT);
    assert!(local.view.sync_dialogs.conflicts.iter().any(|c| c.conflict_id == id && c.remote_preview == "5"));
    skip_rating(&mut local);
    rate(&mut local, 3);
    due(&mut local);
    local.wait_for_background_jobs(WAIT);
    assert!(local.view.sync_dialogs.conflicts.iter().any(|c| c.conflict_id == id && c.local_preview == "3"));
    assert_eq!(cloud_rating(&server), 5);
}

/// 从离屏设置页点击待办续办入口。
#[test]
fn cloud_settings_can_reopen_a_persisted_skip() {
    use cpui::{Context, Offscreen};
    litboard_ui::install_translations();
    let root = tempfile::tempdir().unwrap();
    let server = server();
    let (local, _, id) = seed_skipped(root.path(), &server);
    drop(local);
    let (cfg, lib) = (root.path().join("a/cfg"), root.path().join("a/lib"));
    let mut app = litboard_app::LitBoardApp::open_library(&cfg, &lib).unwrap();
    app.state.set_webdav_transport(Box::new(server));
    act(&mut app.state, SettingsAction::SelectLanguageId("zh-CN".into()));
    app.state.dispatch(UiAction::OpenSettings);
    app.state.view.settings.active_tab = litboard_ui::SettingsTab::Cloud;
    let mut theme = litboard_ui::litboard_light_theme();
    theme.motion = 0.0;
    let mut ctx = Context::new(theme);
    let mut target = Offscreen::new(1280.0, 880.0, 1.0).unwrap();
    for _ in 0..3 { ctx.frame(&mut target, &mut app); }
    click_resume(&mut app, &mut ctx, &mut target);
    app.state.wait_for_background_jobs(WAIT);
    assert!(app.state.view.sync_dialogs.conflicts.iter().any(|c| c.conflict_id == id));
}

/// 点击设置页中的可访问按钮。
fn click_resume(app: &mut litboard_app::LitBoardApp, ctx: &mut cpui::Context, target: &mut cpui::Offscreen) {
    let tree = ctx.accessibility();
    let button = tree.nodes.iter().find(|(_, node)| node.role() == cpui::accesskit::Role::Button && node.label() == Some("对比与处理冲突…")).unwrap().1.bounds().unwrap();
    ctx.input.pointer = Some(((button.x0 + button.x1) as f32 / 2.0, (button.y0 + button.y1) as f32 / 2.0));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.pressed = false;
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
}
