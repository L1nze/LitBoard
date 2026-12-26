//! 启动分区补查防护与同步写回回声抑制端到端回归测试。

#[allow(dead_code)]
mod common;

use common::MockWebDavServer;
use litboard_app::AppState;
use litboard_app::cred_vault::CRED_RANK_EASYSCHOLAR;
use litboard_app::live_enrich::EnrichHttpClient;
use litboard_model::WorkspaceSnapshot;
use litboard_sync::{
    PortableConfigPayload, SyncError, WebDavRequest, WebDavResponse, WebDavTransport,
    encrypt_portable_config,
};
use litboard_ui::{SettingsAction, UiAction};
use std::path::Path;
use std::sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}};
use std::time::{Duration, Instant};

const FOLDER: &str = "https://dav.example.com/dav/LitBoard";
const CONFIG: &str = "https://dav.example.com/dav/LitBoard/config/litboard-config.enc";
const PASS: &str = "secret";
const WAIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct CountingRankClient(AtomicUsize);

impl EnrichHttpClient for CountingRankClient {
    /// 记录分区请求并返回模拟分区数据。
    fn get_text(&self, _url: &str, _: &[(&str, &str)]) -> Result<(u16, String), String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok((200, r#"{"code":200,"data":{"officialRank":{"all":{"sci":"Q1","sciif":"15.0"}}}}"#.into()))
    }

    /// 本测试不发起 POST 请求。
    fn post_text(&self, _: &str, _: &[(&str, &str)], _: &[u8]) -> Result<(u16, String), String> {
        panic!("unexpected post")
    }
}

#[derive(Clone)]
struct CountingDav(Arc<Mutex<(MockWebDavServer, usize)>>);

impl WebDavTransport for CountingDav {
    /// 统计全部 WebDAV 请求并转发至内存桩。
    fn execute(&mut self, req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        let mut guard = self.0.lock().unwrap();
        guard.1 += 1;
        guard.0.execute(req)
    }
}

/// 构造带一篇远端文献及可选加密便携配置的模拟 WebDAV。
fn make_dav(ws: &WorkspaceSnapshot, rank_provider: Option<&str>) -> CountingDav {
    let mut dav = MockWebDavServer::with_remote(FOLDER, ws, &[]);
    if let Some(provider) = rank_provider {
        let payload: PortableConfigPayload = serde_json::from_value(serde_json::json!({
            "version": 2, "updatedAt": 9_999_999_999_999i64, "rankProvider": provider
        })).unwrap();
        let sealed = encrypt_portable_config(&payload, PASS, 1).unwrap();
        dav.files.insert(CONFIG.into(), (sealed.into_bytes(), "\"cfg-1\"".into()));
    }
    CountingDav(Arc::new(Mutex::new((dav, 0))))
}

/// 驱动轮询直到批量补查结束。
fn wait_enrich_idle(app: &mut AppState) {
    let deadline = Instant::now() + WAIT;
    while app.view.integrations.enrich.running {
        assert!(Instant::now() < deadline, "rank refresh timed out");
        app.poll_background_integrations();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 预置含分区密钥与自动同步配置的临时文献库。
fn seed_configured_library(cfg: &Path, lib: &Path, provider: &str) {
    let mut seed = AppState::open_library(cfg, lib).unwrap();
    seed.dispatch(UiAction::SubmitPasteBibtex("@article{n1,title={Nature Study},journal={Nature}}".into()));
    seed.view.settings.rank_provider = provider.into();
    seed.view.settings.rank_key_draft = "saved_key".into();
    seed.view.settings.webdav_url = "https://dav.example.com/dav/".into();
    seed.view.settings.webdav_user = "tester".into();
    seed.view.settings.webdav_password_draft = PASS.into();
    seed.view.settings.webdav_pacing = "unlimited".into();
    seed.view.settings.auto_sync = true;
    seed.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    seed.credentials.set(CRED_RANK_EASYSCHOLAR, "easy_saved_key").unwrap();
}

/// 连续轮询并核对无补查、无同步且请求计数不变。
fn assert_idle(app: &mut AppState, rank_http: &CountingRankClient, dav: &CountingDav, expected_dav: usize) {
    for _ in 0..3 {
        app.poll_background_integrations();
        app.maybe_trigger_auto_sync();
    }
    assert_eq!(rank_http.0.load(Ordering::SeqCst), 0);
    assert!(!app.view.integrations.enrich.running);
    assert!(!app.view.settings.sync_running);
    assert_eq!(dav.0.lock().unwrap().1, expected_dav);
    assert!(app.next_auto_sync_delay().unwrap() > Duration::from_secs(30));
}

/// 启动载入持久化分区密钥时零补查零同步，显式改密后才补查。
#[test]
fn startup_persisted_rank_key_stays_silent_until_explicit_save() {
    let root = tempfile::tempdir().unwrap();
    let (cfg, lib) = (root.path().join("cfg"), root.path().join("lib"));
    seed_configured_library(&cfg, &lib, "easyscholar");

    let db = rusqlite::Connection::open(lib.join("litboard.sqlite")).unwrap();
    let version_before: i64 = db.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap();
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    let rank_http = Arc::new(CountingRankClient::default());
    let dav = make_dav(&serde_json::from_value(serde_json::json!({})).unwrap(), None);
    app.set_enrich_client(rank_http.clone());
    app.set_webdav_transport(Box::new(dav.clone()));
    assert_idle(&mut app, &rank_http, &dav, 0);
    let version_after: i64 = db.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap();
    assert_eq!(version_before, version_after);

    app.view.settings.rank_key_draft = "updated_key".into();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    app.poll_background_integrations();
    wait_enrich_idle(&mut app);
    assert_eq!(rank_http.0.load(Ordering::SeqCst), 1);
    assert!(app.view.visible_papers[0].journal_rank.contains("Q1"));
}

/// 同步写回与远端便携配置不触发回声自动同步与分区补查。
#[test]
fn sync_writeback_suppresses_echo_sync_and_rank_refresh() {
    let root = tempfile::tempdir().unwrap();
    let (cfg, lib) = (root.path().join("cfg"), root.path().join("lib"));
    seed_configured_library(&cfg, &lib, "scigreat");
    let remote_ws: WorkspaceSnapshot = serde_json::from_value(serde_json::json!({
        "papers": [{"id": "p_remote", "title": "Remote Science", "venue": "Science", "updatedAt": 5000}]
    })).unwrap();
    let dav = make_dav(&remote_ws, Some("easyscholar"));
    let rank_http = Arc::new(CountingRankClient::default());
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    app.set_enrich_client(rank_http.clone());
    app.set_webdav_transport(Box::new(dav.clone()));
    let id = app.view.visible_papers[0].id.clone();
    app.dispatch(UiAction::SetPaperRating(id, 4));
    app.maybe_trigger_auto_sync();
    assert!(app.next_auto_sync_delay().unwrap() <= Duration::from_secs(5));
    app.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    app.wait_for_background_jobs(WAIT);
    assert!(app.view.sync_status.contains("云同步完成"), "{}", app.view.sync_status);
    assert_eq!(app.view.visible_papers.len(), 2);
    assert_eq!(app.settings.rank_provider, "easyscholar");
    let requests = dav.0.lock().unwrap().1;
    assert_idle(&mut app, &rank_http, &dav, requests);
}
