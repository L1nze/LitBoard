//! 真对齐集成测试：ureq >64KB 二进制无损、后台同步取消/自动同步、真实 HTTP 探测与 10 套主题。

mod common;

use common::{MockWebDavServer, render_app_png, unique_temp_dir};
use litboard_app::AppState;
use litboard_app::settings_probes::ServiceEndpoints;
use litboard_app::settings_webdav::WebDavClient;
use litboard_research::{ResearchDb, ResearchWork};
use litboard_sync::{SyncError, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport};
use litboard_ui::{SettingsAction, SettingsTab, ThemePreset, UiAction, UiPalette, theme_for_preset};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 在 `127.0.0.1:0` 启动最小真实 HTTP 测试服务并处理指定次请求。
fn spawn_http_server(
    max_requests: usize,
    handler: impl Fn(&str, &str, &[u8]) -> (u16, &'static str, Vec<u8>) + Send + Sync + 'static,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let handler = Arc::new(handler);
    std::thread::spawn(move || {
        for _ in 0..max_requests {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let (method, path, body) = read_http_request(&mut stream);
            let (status, ctype, resp_body) = handler(&method, &path, &body);
            let head = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                resp_body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&resp_body);
            let _ = stream.flush();
        }
    });
    format!("http://{addr}")
}

/// 解析单次 HTTP/1.1 请求行、Content-Length 与原始二进制请求体。
fn read_http_request(stream: &mut TcpStream) -> (String, String, Vec<u8>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut chunk).unwrap_or(0);
        if n == 0 { return (String::new(), String::new(), Vec::new()); }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break pos; }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_owned();
    let path = parts.next().unwrap_or("/").to_owned();
    let content_len: usize = lines
        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse().ok()))
        .unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut chunk).unwrap_or(0);
        if n == 0 { break; }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);
    (method, path, body)
}

#[test]
fn webdav_client_lossless_binary_roundtrip_over_64kb_gzip() {
    // 构造 >80KB 含无效 UTF-8 字节与 gzip 头尾的二进制负载
    let mut payload = vec![0x1f, 0x8b, 0x08, 0x00, 0xff, 0xfe, 0x00, 0x80];
    let mut state: u32 = 0x1234_5678;
    for _ in 0..84_000 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        payload.push((state >> 24) as u8);
    }
    let stored: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let s2 = Arc::clone(&stored);
    let base = spawn_http_server(2, move |method, _path, body| match method {
        "PUT" => { *s2.lock().unwrap() = body.to_vec(); (201, "application/octet-stream", Vec::new()) }
        "GET" => (200, "application/octet-stream", s2.lock().unwrap().clone()),
        _ => (405, "text/plain", Vec::new()),
    });

    let mut client = WebDavClient::default();
    let put_resp = client.execute(WebDavRequest {
        method: WebDavMethod::Put,
        url: format!("{base}/dav/blob.bin.gz"),
        headers: BTreeMap::new(),
        body: payload.clone(),
    }).expect("PUT binary");
    assert_eq!(put_resp.status, 201);
    let get_resp = client.execute(WebDavRequest {
        method: WebDavMethod::Get,
        url: format!("{base}/dav/blob.bin.gz"),
        headers: BTreeMap::new(),
        body: Vec::new(),
    }).expect("GET binary");
    assert_eq!(get_resp.status, 200);
    assert_eq!(get_resp.body.len(), payload.len());
    assert_eq!(get_resp.body, payload, "binary payload corrupted during ureq roundtrip");
}

struct SlowTransport(Arc<Mutex<usize>>);
impl WebDavTransport for SlowTransport {
    fn execute(&mut self, _req: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        *self.0.lock().unwrap() += 1;
        std::thread::sleep(Duration::from_millis(160));
        Ok(WebDavResponse { status: 404, headers: BTreeMap::new(), body: Vec::new() })
    }
}

#[test]
fn background_sync_is_nonblocking_supports_stop_cancel_and_auto_sync() {
    let root = unique_temp_dir("litboard-bg-sync");
    let (cfg, lib) = (root.join("cfg"), root.join("lib"));
    let mut state = AppState::open_library(&cfg, &lib).expect("open");
    state.view.settings.webdav_url = "https://dav.example.com/dav/".into();
    state.view.settings.webdav_user = "bob".into();
    state.view.settings.webdav_password_draft = "pw".into();
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));

    // 1. 验证 RunSyncNow 立即返回不阻塞主线程，且 StopSync 真触发 CancelToken 中止
    let calls = Arc::new(Mutex::new(0usize));
    state.set_webdav_transport(Box::new(SlowTransport(Arc::clone(&calls))));
    let t0 = Instant::now();
    state.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    assert!(t0.elapsed() < Duration::from_millis(80), "RunSyncNow blocked UI thread");
    assert!(state.view.settings.sync_running);
    state.dispatch(UiAction::Settings(SettingsAction::StopSync));
    state.wait_for_background_jobs(Duration::from_secs(2));
    assert!(!state.view.settings.sync_running);
    assert!(state.view.settings.remote_status.contains("取消") || state.view.settings.remote_status.contains("停止"));

    // 2. 验证 auto_sync 定时触发静默后台同步
    let empty_ws = litboard_model::WorkspaceSnapshot {
        papers: vec![], notes: vec![], folders: vec![], saved_searches: vec![],
        tag_colors: Default::default(), tag_color_records: vec![],
    };
    let server = MockWebDavServer::with_remote("https://dav.example.com/dav/LitBoard", &empty_ws, &[]);
    state.set_webdav_transport(Box::new(server));
    state.set_auto_sync_interval(Duration::from_millis(15));
    std::thread::sleep(Duration::from_millis(25));
    state.maybe_trigger_auto_sync();
    assert!(state.view.settings.sync_running);
    state.wait_for_background_jobs(Duration::from_secs(2));
    assert!(!state.view.settings.sync_running);
    assert!(state.view.sync_status.contains("云同步完成"));
    drop(state);
    let _ = fs::remove_dir_all(&root);
}

/// 启动翻译、期刊分区与调研数据源的 HTTP 夹具。
fn spawn_probe_server() -> String {
    spawn_http_server(8, |_method, path, _body| {
        if path.starts_with("/open/getPublicationRank") {
            (200, "application/json", r#"{"code":200,"data":{"officialRank":{"all":{"sci":"Q1","sciUp":"1区","sciif":"64.8"}}}}"#.as_bytes().to_vec())
        } else if path.starts_with("/v1/chat/completions") {
            (200, "application/json", r#"{"choices":[{"message":{"content":"这是一次真实译文回传"}}]}"#.as_bytes().to_vec())
        } else if path.starts_with("/cr/works/10.1000%2Fcr1") {
            (200, "application/json", br#"{"message":{"DOI":"10.1000/cr1","abstract":"<jats:p>Crossref real abstract.</jats:p>"}}"#.to_vec())
        } else if path.starts_with("/oa/works/https://doi.org/10.1000%2Foa1") {
            (200, "application/json", br#"{"doi":"https://doi.org/10.1000/oa1","abstract_inverted_index":{"OpenAlex":[0],"abstract":[1],"restored.":[2]}}"#.to_vec())
        } else if path.starts_with("/oa/works") || path.starts_with("/cr/works") {
            (200, "application/json", br#"{"results":[]}"#.to_vec())
        } else {
            (404, "application/json", b"{}".to_vec())
        }
    })
}

/// 向调研库预置两篇缺摘要文献（分别命中 Crossref 与 OpenAlex 回填）。
fn seed_missing_abstracts(cfg: &Path) {
    let mut rdb = ResearchDb::open(&cfg.join("research")).expect("rdb");
    rdb.upsert_works(&[
        ResearchWork { id: "local:p1".into(), doi: "10.1000/cr1".into(), title: "Paper CR".into(), ..Default::default() },
        ResearchWork { id: "local:p2".into(), doi: "10.1000/oa1".into(), title: "Paper OA".into(), ..Default::default() },
    ]).expect("seed");
    assert_eq!(rdb.stats().unwrap().with_abstract, 0);
    drop(rdb);
}

/// 将各数据源指向回环测试服务，并保存探测设置。
fn open_probe_state(cfg: &Path, lib: &Path, base: String) -> AppState {
    let mut state = AppState::open_library(cfg, lib).expect("open");
    state.set_service_endpoints(ServiceEndpoints {
        openalex_base: format!("{base}/oa"),
        crossref_base: format!("{base}/cr"),
        elsevier_base: format!("{base}/els"),
        url_rewrites: vec![
            ("https://www.easyscholar.cc".into(), base.clone()),
            ("https://api.openai.com".into(), base.clone()),
        ],
    });
    state.view.settings.translator_provider = "openai".into();
    state.view.settings.translator_key_draft = "sk-test".into();
    state.view.settings.rank_provider = "easyscholar".into();
    state.view.settings.rank_key_draft = "es-test".into();
    state.view.settings.openalex_email = "researcher@example.edu".into();
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    state
}

/// 验证真实 HTTP 探测及调研库摘要回填。
#[test]
fn real_http_probes_translator_journal_rank_sources_and_abstract_backfill() {
    let root = unique_temp_dir("litboard-real-probes");
    let (cfg, lib) = (root.join("cfg"), root.join("lib"));
    let base = spawn_probe_server();
    seed_missing_abstracts(&cfg);
    let mut state = open_probe_state(&cfg, &lib, base);

    let wait = Duration::from_secs(3);
    state.dispatch(UiAction::Settings(SettingsAction::TestTranslator));
    state.dispatch(UiAction::Settings(SettingsAction::TestJournalRank));
    state.dispatch(UiAction::Settings(SettingsAction::TestResearchSources));
    state.dispatch(UiAction::Settings(SettingsAction::BackfillResearchAbstracts));
    state.wait_for_background_jobs(wait);

    assert!(state.view.settings.translator_test_status.contains("真实译文回传"), "got: {}", state.view.settings.translator_test_status);
    assert!(state.view.settings.rank_test_status.contains("Nature") && state.view.settings.rank_test_status.contains("Q1"), "got: {}", state.view.settings.rank_test_status);
    assert!(state.view.settings.sources_test_status.contains("HTTP 200"), "got: {}", state.view.settings.sources_test_status);
    assert!(state.view.settings.research_status.contains("补全 2 篇"), "got: {}", state.view.settings.research_status);
    assert!(lib.join("research.db").is_file());
    let original = ResearchDb::open(&cfg.join("research")).expect("old source");
    assert_eq!(original.stats().unwrap().with_abstract, 0);
    drop(original);
    let rdb2 = ResearchDb::open(&lib).expect("rdb2");
    assert_eq!(rdb2.stats().unwrap().with_abstract, 2);

    assert!(!state.view.settings.research_stats_text.contains("向量"));
    drop(state);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn all_10_electron_themes_have_distinct_palettes_and_render_screenshots() {
    let presets = ThemePreset::ELECTRON_ALL;
    assert_eq!(presets.len(), 10);
    assert_eq!(presets.iter().filter(|p| !p.is_dark()).count(), 5);
    assert_eq!(presets.iter().filter(|p| p.is_dark()).count(), 5);
    let mut seen_pages = Vec::new();
    for p in presets {
        let pal = UiPalette::for_preset(p);
        let th = theme_for_preset(p);
        assert_eq!(th.is_dark(), p.is_dark());
        assert!(!seen_pages.contains(&pal), "duplicate palette for {p:?}");
        seen_pages.push(pal);
    }
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/settings-screenshots");
    render_app_png(&out_dir.join("settings-tokyonight.png"), |app| {
        app.state.dispatch(UiAction::Settings(SettingsAction::SelectThemeId("dark-tokyonight".into())));
        app.state.dispatch(UiAction::OpenSettings);
        app.state.view.settings.active_tab = SettingsTab::Prefs;
    });
    render_app_png(&out_dir.join("settings-gruvbox.png"), |app| {
        app.state.dispatch(UiAction::Settings(SettingsAction::SelectThemeId("light-gruvbox".into())));
        app.state.dispatch(UiAction::OpenSettings);
        app.state.view.settings.active_tab = SettingsTab::Prefs;
    });
}
