//! 仅使用临时目录、模拟传输和本机回环的集成测试。
#![forbid(unsafe_code)]
#[allow(dead_code)]
mod common;

use common::{MockWebDavServer, unique_temp_dir};
use litboard_agent::{ApiDialect, SessionStore};
use litboard_app::{AppState, LitBoardApp, live_update::{APP_CURRENT_VERSION, ReleaseAsset, download_verified_update},
    live_word::{MockWordTransport, WordDocInfo}, live_word_transport::encode_word_payload_json};
use litboard_integrations::{WordBridgeTransport, WordCommand, parse_citation_field_code};
use litboard_model::WorkspaceSnapshot;
use litboard_net::{CancelToken, UrlPolicy};
use litboard_platform::{ClipboardAction, DialogRequest};
use litboard_research::{EMBED_RECIPE, ResearchDb};
use litboard_sync::{load_sync_base, save_sync_base};
use litboard_ui::{AgentAction, ExportFormat, IntegrationAction, SettingsAction, UiAction};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::{BufRead, BufReader, Read, Write}, net::{TcpListener, TcpStream}, path::Path, thread, time::{Duration, Instant}};

const WAIT: Duration = Duration::from_secs(10);
const BIB: &str = "@article{local2026, title={Local Edit}, author={Lin, A}, year={2026}}";

/// 只使用临时目录打开真实 SQLite 库。
fn open(dir: &Path) -> AppState {
    AppState::open_library(&dir.join("cfg"), &dir.join("lib")).unwrap()
}

/// 注入带一篇远端文献的 WebDAV 桩。
fn sync_state(root: &Path) -> AppState {
    let mut state = open(root);
    state.view.settings.webdav_url = "https://dav.example.com/dav/".into();
    state.view.settings.webdav_user = "mock".into();
    state.view.settings.webdav_password_draft = "offline".into();
    state.view.settings.webdav_folder = "LitBoard".into();
    let remote: WorkspaceSnapshot = serde_json::from_value(json!({"papers":[{"id":"remote","title":"Remote Paper"}]})).unwrap();
    state.set_webdav_transport(Box::new(MockWebDavServer::with_remote("https://dav.example.com/dav/LitBoard", &remote, &[])));
    state
}

/// 正在同步时保留尚未纳入快照的新文献。
#[test]
fn concurrent_edit_survives_sync() {
    let root = unique_temp_dir("lb-sync-edit");
    let mut state = sync_state(&root);
    state.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    assert!(state.view.settings.sync_running);
    state.dispatch(UiAction::SubmitPasteBibtex(BIB.into()));
    state.wait_for_background_jobs(WAIT);
    assert!(state.view.sync_status.contains("重新同步"), "{}", state.view.sync_status);
    assert_eq!(state.view.visible_papers[0].title, "Local Edit");
    assert!(load_sync_base(&root.join("cfg")).is_none());
    drop(state);
    assert_eq!(open(&root).view.visible_papers[0].title, "Local Edit");
    fs::remove_dir_all(root).unwrap();
}

/// 拒绝过期的手动恢复计划。
#[test]
fn manual_plan_expires_on_edit() {
    let root = unique_temp_dir("lb-sync-preview");
    let mut state = sync_state(&root);
    state.dispatch(UiAction::Settings(SettingsAction::PrepareRemoteRestore));
    state.wait_for_background_jobs(WAIT);
    assert!(state.view.sync_dialogs.remote_plan_open);
    state.dispatch(UiAction::SubmitPasteBibtex(BIB.into()));
    state.dispatch(UiAction::Settings(SettingsAction::ApplyRemotePlan));
    assert!(state.view.sync_dialogs.plan_status.contains("重新同步"));
    assert_eq!(state.view.visible_papers[0].title, "Local Edit");
    drop(state);
    fs::remove_dir_all(root).unwrap();
}

/// 模拟 SQLite 写入失败且保留原基线。
#[test]
fn failed_replace_does_not_advance_base() {
    let root = unique_temp_dir("lb-sync-sql");
    let (cfg, base) = (root.join("cfg"), serde_json::from_value(json!({})).unwrap());
    save_sync_base(&cfg, &base).unwrap();
    let mut state = sync_state(&root);
    rusqlite::Connection::open(root.join("lib/litboard.sqlite")).unwrap().execute_batch(
        "CREATE TRIGGER refuse BEFORE INSERT ON papers BEGIN SELECT RAISE(ABORT,'mock refusal'); END;"
    ).unwrap();
    state.dispatch(UiAction::Settings(SettingsAction::RunSyncNow));
    state.wait_for_background_jobs(WAIT);
    assert!(state.view.sync_status.contains("mock refusal"), "{}", state.view.sync_status);
    assert_eq!(load_sync_base(&cfg), Some(base));
    assert!(state.view.visible_papers.is_empty());
    drop(state);
    fs::remove_dir_all(root).unwrap();
}

/// 域代码对齐，解除关联仅改变独立副本。
#[test]
fn word_apply_and_unlink_copy() {
    let dir = unique_temp_dir("lb-word");
    let src = dir.join("paper.docx");
    fs::write(&src, b"unchanged").unwrap();
    let id = src.to_string_lossy().into_owned();
    let mut mock = MockWordTransport::default();
    mock.docs.push(WordDocInfo { id: id.clone(), name: "paper.docx".into(), read_only: false });
    mock.fields_by_doc.insert(id.clone(), vec![("ZOTERO_ITEM bad".into(), "keep".into()), ("ZOTERO_ITEM".into(), "old".into())]);
    let code = r#"{"version":1,"items":[{"paperId":"p1"}]}"#;
    let apply = WordCommand::Apply { document_id: id.clone(), results: vec![String::new(), "new".into()],
        codes: vec![String::new(), code.into()], bibliography: vec![], format_spec: String::new() };
    let payload: Value = serde_json::from_str(&encode_word_payload_json(&id, &apply).unwrap()).unwrap();
    assert_eq!(payload["codes"][1], code);
    assert!(mock.invoke(&id, apply).unwrap().ok);
    let original = mock.fields_by_doc[&id].clone();
    assert_eq!(original[0].1, "keep");
    assert_eq!(parse_citation_field_code(&original[1].0).unwrap().items[0].paper_id, "p1");
    let unlink = || WordCommand::Unlink { document_id: id.clone() };
    let copy = mock.invoke(&id, unlink()).unwrap();
    assert!(copy.ok && !mock.invoke(&id, unlink()).unwrap().ok);
    assert_eq!(fs::read(&copy.result).unwrap(), b"unchanged");
    assert_eq!(fs::read(src).unwrap(), b"unchanged");
    assert_eq!(mock.fields_by_doc[&id], original);
    assert_eq!(mock.fields_by_doc[&copy.result].len(), 1);
    fs::remove_dir_all(dir).unwrap();
}

/// 读取回环请求头和正文。
fn request(stream: &TcpStream) -> String {
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") { assert_ne!(reader.read_line(&mut headers).unwrap(), 0); }
    let len = headers.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
    let mut body = vec![0; len];
    reader.read_exact(&mut body).unwrap();
    headers + &String::from_utf8(body).unwrap()
}

/// 按顺序应答固定次数的回环请求。
fn serve(n: usize, reply: impl Fn(usize, String) -> String + Send + 'static) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let thread = thread::spawn(move || {
        for i in 0..n {
            let (mut stream, _) = listener.accept().unwrap();
            let body = reply(i, request(&stream));
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    (base, thread)
}

/// 校验清单、显式摘要、篡改和回环门禁。
#[test]
fn verified_update_never_publishes_tampered_bytes() {
    assert_eq!(APP_CURRENT_VERSION, env!("CARGO_PKG_VERSION"));
    let (dir, hash) = (unique_temp_dir("lb-updates"), format!("{:x}", Sha256::digest(b"package")));
    let sums = format!("{hash}  LitBoard-test.exe\n");
    let (base, server) = serve(3, move |i, req| match i {
        0 => { assert!(req.starts_with("GET /SHA256SUMS ")); sums.clone() }
        1 => "package".into(),
        _ => "tampered".into(),
    });
    let mut asset = ReleaseAsset { name: "LitBoard-test.exe".into(), url: format!("{base}/LitBoard-test.exe"),
        digest: None, sums_url: format!("{base}/SHA256SUMS") };
    let cancel = CancelToken::new();
    assert!(download_verified_update(&asset, &dir, UrlPolicy::PublicHttpsOnly, &cancel).is_err());
    let ready = download_verified_update(&asset, &dir, UrlPolicy::HttpsOrLocalhost, &cancel).unwrap();
    asset.digest = Some(format!("sha256:{hash}"));
    let err = download_verified_update(&asset, &dir, UrlPolicy::HttpsOrLocalhost, &cancel).unwrap_err();
    assert!(err.contains("SHA-256"));
    assert_eq!(fs::read(ready).unwrap(), b"package");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    server.join().unwrap();
    fs::remove_dir_all(dir).unwrap();
}

/// 真实提交向量请求并检查双库覆盖度。
#[test]
fn embeddings_use_vault_and_write_vectors() {
    let root = unique_temp_dir("lb-embed");
    let mut state = open(&root);
    state.dispatch(UiAction::SubmitPasteBibtex(BIB.into()));
    state.dispatch(UiAction::Settings(SettingsAction::RegisterLibraryResearch));
    let (base, server) = serve(2, |i, req| {
        assert!(req.starts_with("POST /v1/embeddings "));
        assert!(req.contains("Bearer mock-embed-key"));
        if i == 1 { assert!(req.contains("Local Edit")); }
        json!({"data":[{"embedding":[0.5, 0.4],"index":0}]}).to_string()
    });
    state.view.settings.embed_base_url = format!("{base}/v1");
    state.view.settings.embed_model = "vector-model".into();
    state.view.settings.embed_key_draft = "mock-embed-key".into();
    state.dispatch(UiAction::Settings(SettingsAction::TestEmbedding));
    assert!(state.view.settings.embed_status.contains("拒绝"));
    state.view.settings.embed_provider = "ollama".into();
    for action in [SettingsAction::TestEmbedding, SettingsAction::BuildEmbeddingIndex] {
        state.dispatch(UiAction::Settings(action));
        state.wait_for_background_jobs(WAIT);
        assert!(!state.view.settings.embed_status.contains("失败"), "{}", state.view.settings.embed_status);
    }
    let db = ResearchDb::open(&root.join("cfg/research")).unwrap();
    assert_eq!(db.vec_coverage("vector-model", EMBED_RECIPE).unwrap().matched, 1);
    server.join().unwrap();
    drop((state, db));
    fs::remove_dir_all(root).unwrap();
}

/// 生成中写工具等待审批及执行后的检查点可读。
#[test]
fn agent_checkpoints_bracket_write_and_block_steering() {
    let dir = unique_temp_dir("lb-checkpoint");
    let mut state = AppState::with_synthetic_count(1);
    state.view.settings.allow_steering = false;
    state.apply_picked_settings_path("agent", &dir);
    let (store, sid) = (SessionStore::at_workspace_root(&dir), state.view.agent.active_session_id.clone().unwrap());
    let id = state.view.visible_papers[0].id.as_str().to_owned();
    let (base, server) = tool_server(store.clone(), sid.clone(), id);
    state.configure_agent_provider(base, "mock", "test", Some(ApiDialect::Chat));
    state.dispatch(UiAction::SendAgentPrompt("tag".into()));
    for action in [UiAction::Agent(AgentAction::EnqueueSteering("blocked".into())), UiAction::SendAgentPrompt("blocked".into())] {
        assert!(state.dispatch(action).toast.unwrap().contains("已关闭"));
    }
    let limit = Instant::now() + WAIT;
    while state.view.agent.is_streaming && Instant::now() < limit {
        state.poll_agent_events();
        if let Some(a) = state.view.agent.pending_approval.clone() {
            assert_eq!(store.read(&sid).unwrap().checkpoint_phase, "before_tool");
            state.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(a.id)));
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(store.read(&sid).unwrap().checkpoint_phase, "turn_end");
    assert!(state.view.agent.pending_steering.is_empty() && state.view.visible_papers[0].tags.contains(&"checked".to_owned()));
    server.join().unwrap();
    fs::remove_dir_all(dir).unwrap();
}

/// 下一次请求到达时，工具结果必须已落盘。
fn tool_server(store: SessionStore, sid: String, id: String) -> (String, thread::JoinHandle<()>) {
    serve(2, move |i, _| {
        let args = json!({"paperId":id,"addTags":["checked"]}).to_string();
        let delta = if i == 0 {
            json!({"tool_calls":[{"index":0,"id":"write","function":{"name":"update_paper_tags","arguments":args}}]})
        } else {
            let doc = store.read(&sid).unwrap();
            assert_eq!(doc.checkpoint_phase, "after_tool");
            assert_eq!(doc.messages.last().unwrap().tool_call_id.as_deref(), Some("write"));
            json!({"content":"done"})
        };
        format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices":[{"delta":delta}]}))
    })
}

/// 启动沿用自定义路径，提交错误阻止发送。
#[test]
fn session_commit_failure_is_visible() {
    let root = unique_temp_dir("lb-session");
    let custom = root.join("agent");
    open(&root).apply_picked_settings_path("agent", &custom);
    let mut state = open(&root);
    let store = SessionStore::at_workspace_root(&custom);
    let entry = store.list().unwrap().remove(0);
    assert_eq!(state.view.agent.active_session_id.as_deref(), Some(entry.id.as_str()));
    let file = store.sessions_root().join(entry.dir).join("session.json");
    fs::rename(&file, file.with_extension("json.bak")).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(store.read(&entry.id).is_ok());
    state.configure_agent_provider("http://127.0.0.1:1", "", "test", Some(ApiDialect::Chat));
    let fx = state.dispatch(UiAction::SendAgentPrompt("retry".into()));
    assert!(fx.toast.unwrap().contains("会话保存失败"));
    assert!(!state.view.agent.is_streaming);
    drop(state);
    fs::remove_dir_all(root).unwrap();
}

/// 导出内容与剪贴板一致，自动主题不强制预设。
#[test]
fn native_save_and_system_appearance() {
    use ExportFormat::*;
    let root = unique_temp_dir("lb-export");
    let mut state = open(&root);
    state.dispatch(UiAction::SubmitPasteBibtex(BIB.into()));
    for fmt in [Bibtex, Ris, CslJson, Csv, JsonBackup] {
        let fx = state.dispatch(UiAction::Integration(IntegrationAction::RequestLibraryExport(fmt)));
        let Some(DialogRequest::SaveExport { default_name }) = fx.file_dialog else { panic!() };
        let path = root.join(default_name);
        state.dispatch(UiAction::Integration(IntegrationAction::ExportLibraryTo(fmt, path.clone())));
        let ClipboardAction::CopyText(expected) = state.dispatch(UiAction::ExecuteExport(fmt)).clipboard.unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
        assert!(expected.contains("Local Edit"));
    }
    let fx = state.dispatch(UiAction::Settings(SettingsAction::SelectThemeId("auto".into())));
    assert!(fx.theme_preset.is_none());
    assert_eq!(fx.appearance.unwrap().to_cpui(), cpui::Appearance::System);
    drop(state);
    litboard_ui::install_translations();
    let mut app = LitBoardApp::open_library(&root.join("cfg"), &root.join("lib")).unwrap();
    let mut ctx = cpui::Context::new(litboard_ui::litboard_dark_theme());
    ctx.set_appearance(cpui::Appearance::Dark);
    ctx.frame(&mut cpui::Offscreen::new(1280.0, 820.0, 1.0).unwrap(), &mut app);
    assert_eq!(ctx.appearance(), cpui::Appearance::System);
    drop(app);
    fs::remove_dir_all(root).unwrap();
}
