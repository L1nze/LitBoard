//! 真实会话回执及运行中权限收紧回归。
use super::{drain_req, spawn_sse_server, wait_for_approval};
use litboard_agent::{ApiDialect, SessionStore};
use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_ui::{AgentAction, SettingsAction, UiAction};
use serde_json::{Value, json};
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// 创建含一篇文献的隔离会话测试应用。
fn fixture() -> (tempfile::TempDir, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let mut svc = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    svc.replace_all(serde_json::from_value(json!({"papers":[{"id":"p1","title":"Original"}]})).unwrap()).unwrap();
    drop(svc);
    let app = AppState::open_library(dir.path(), dir.path()).unwrap();
    (dir, app)
}

/// 构造模型调用文献标签更新工具的事件帧。
fn write_frame() -> String {
    format!("data: {}", json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"write1","function":{"name":"update_paper_tags","arguments":json!({"paperId":"p1","addTags":["confirmed"]}).to_string()}}]}}]}))
}

/// 构造模型结束回复的事件帧。
fn final_frame() -> String { r#"data: {"choices":[{"delta":{"content":"done"}}]}"#.into() }

/// 配置模拟模型服务并发起助手请求。
fn start(app: &mut AppState, base: String) {
    app.configure_agent_provider(base, "synthetic-key", "mock-model", Some(ApiDialect::Chat));
    app.dispatch(UiAction::SendAgentPrompt("test write".into()));
}

/// 轮询助手事件直至流式回复结束。
fn finish(app: &mut AppState) {
    let end = Instant::now() + Duration::from_secs(5);
    while app.view.agent.is_streaming && Instant::now() < end {
        app.poll_agent_events();
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.view.agent.is_streaming);
}

/// 读取当前会话已保存的标签更新工具回执。
fn receipt(dir: &Path, app: &AppState) -> Value {
    let store = SessionStore::at_workspace_root(dir);
    let doc = store.read(app.view.agent.active_session_id.as_deref().unwrap()).unwrap();
    let msg = doc.messages.iter().find(|m| m.tool_call_id.as_deref() == Some("write1")).unwrap();
    serde_json::from_str(&msg.content).unwrap()
}

/// 验证会话回执包含实际提交的文献标签。
#[test]
fn committed_write_receipt_contains_real_record() {
    let (dir, mut app) = fixture();
    let (base, server) = spawn_sse_server(vec![vec![write_frame(), "data: [DONE]".into()], vec![final_frame(), "data: [DONE]".into()]]);
    start(&mut app, base);
    let approval = wait_for_approval(&mut app);
    app.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(approval)));
    finish(&mut app);
    server.join().unwrap();
    let result = receipt(dir.path(), &app);
    assert_eq!(result["ok"], true);
    assert_eq!(result["paperId"], "p1");
    assert_eq!(result["tags"], json!(["confirmed"]));
    let saved = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(saved.workspace().papers[0].tags, ["confirmed"]);
}

/// 验证写入冲突回执报告失败且保留他处提交。
#[test]
fn conflicting_write_returns_failure_to_session() {
    let (dir, mut app) = fixture();
    let (base, server) = spawn_sse_server(vec![vec![write_frame(), "data: [DONE]".into()], vec![final_frame(), "data: [DONE]".into()]]);
    start(&mut app, base);
    let approval = wait_for_approval(&mut app);
    let mut other = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let mut paper = other.workspace().papers[0].clone();
    paper.title = "Other committed title".into();
    other.upsert_paper(paper);
    other.save_incremental().unwrap().into_result().unwrap();
    app.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(approval)));
    finish(&mut app);
    server.join().unwrap();
    let result = receipt(dir.path(), &app);
    assert_eq!(result["ok"], false);
    assert!(result["error"].as_str().unwrap().contains("冲突"));
    assert!(app.has_unsaved_library_changes());
    let saved = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(saved.workspace().papers[0].title, "Other committed title");
    assert!(saved.workspace().papers[0].tags.is_empty());
}

/// 在模型首个工具调用发出前，由测试主线程确定性控制权限切换。
fn gated_server() -> (String, mpsc::Receiver<()>, mpsc::Sender<()>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (ready_tx, ready_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        for frame in [write_frame(), final_frame()] {
            let (mut stream, _) = listener.accept().unwrap();
            drain_req(&mut stream);
            if frame.contains("write1") {
                ready_tx.send(()).unwrap();
                go_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{frame}\n\ndata: [DONE]\n\n").unwrap();
        }
    });
    (base, ready_rx, go_tx, server)
}

/// 验证流式回复中权限收紧后当轮写入仍需审批。
#[test]
fn tightening_full_during_stream_requires_approval_in_same_turn() {
    let (dir, mut app) = fixture();
    app.view.settings.permission_mode = "full".into();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    let (base, ready, go, server) = gated_server();
    start(&mut app, base);
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    let fx = app.dispatch(UiAction::CycleAgentPermissionMode);
    assert!(fx.toast.is_none());
    assert_eq!(app.view.settings.permission_mode, "auto");
    go.send(()).unwrap();
    let approval = wait_for_approval(&mut app);
    app.dispatch(UiAction::Agent(AgentAction::DenyToolCall(approval)));
    finish(&mut app);
    server.join().unwrap();
    assert_eq!(receipt(dir.path(), &app)["ok"], false);
    assert!(WorkspaceService::open(dir.path(), dir.path()).unwrap().workspace().papers[0].tags.is_empty());
}

/// 会话下载产物仍须通过正式库独立审批。
#[test]
fn session_pdf_intake_requires_own_approval() {
    use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
    use litboard_research::{ResearchDb, ResearchWork};
    use sha2::{Digest, Sha256};
    let (dir, mut app) = fixture();
    let mut db = ResearchDb::open(dir.path()).unwrap();
    db.upsert_works(&[ResearchWork { id: "W123456".into(), title: "Downloaded Test".into(), doi: "10.1000/downloaded".into(), ..Default::default() }]).unwrap();
    let bytes = build_sample_pdf("Downloaded Test", &[SamplePageSpec::new(595.0, 842.0, &["approval test"])], &[]);
    let sid = app.view.agent.active_session_id.clone().unwrap();
    let store = SessionStore::at_workspace_root(dir.path());
    let att = store.save_downloaded_pdf(&sid, "Downloaded.pdf", &bytes, "W123456", &hex::encode(Sha256::digest(&bytes))).unwrap();
    let frame = |call_id, file: &str| format!("data: {}", json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":call_id,"function":{"name":"add_pdfs_to_folder","arguments":json!({"files":[{"file":file,"workId":"W123456"}]}).to_string()}}]}}]}));
    let done = "data: [DONE]".to_owned();
    let (base, server) = spawn_sse_server(vec![vec![frame("denied-intake", &att.rel_path), done.clone()], vec![frame("approved-intake", &att.id), done.clone()], vec![final_frame(), done]]);
    start(&mut app, base);
    let first = wait_for_approval(&mut app);
    assert_eq!(first, "denied-intake");
    app.dispatch(UiAction::Agent(AgentAction::DenyToolCall(first)));
    let second = wait_for_approval(&mut app);
    assert_eq!(second, "approved-intake");
    assert_eq!(WorkspaceService::open(dir.path(), dir.path()).unwrap().workspace().papers.len(), 1);
    app.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(second)));
    finish(&mut app);
    server.join().unwrap();
    let saved = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(saved.workspace().papers.len(), 2);
    assert_eq!(store.read(&sid).unwrap().attachments.len(), 1);
}
