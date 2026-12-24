//! P1+P2+P3 调研工具链端到端测试：计划证据链、会话文件、多模态三协议编码、引文图与 OA PDF 校验。

use litboard_agent::{
    ApiDialect, ChatMessage, ChatRequest, MessageMedia, PermissionMode, SessionStore,
    ToolExecutionContext, ToolOutcome, ToolRegistry, ApprovalLedger, convert_request_body,
    fetch_oa_pdf, register_download_tools, register_plan_tools, register_research_tools,
    register_session_file_tools, research_tool_definitions, ResearchToolDeps, SharedGraphSlot,
    SharedPlanState, SharedTranscriptSlot,
};
use litboard_net::{CancelToken, LiveHttpClient};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{LiveDiscoveryClient, ResearchWork, SharedResearchDb};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

/// 启动单次返回预设字节与状态码的本机 HTTP 测试服务。
fn spawn_bytes_server(content_type: &'static str, body: Vec<u8>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            drain_head(&mut s);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(&body);
        }
    });
    (base, handle)
}

/// 排空 HTTP 请求头。
fn drain_head(stream: &mut TcpStream) {
    let mut r = BufReader::new(stream.try_clone().expect("clone"));
    let mut line = String::new();
    while r.read_line(&mut line).unwrap_or(0) > 0 {
        if line == "\r\n" || line == "\n" { break; }
        line.clear();
    }
}

#[test]
fn multimodal_media_and_evidence_aliases_encode_across_three_protocols() {
    let req = ChatRequest {
        model: "claude-sonnet-4".into(),
        messages: vec![
            ChatMessage {
                role: "user".into(),
                content: "分析这张实验图".into(),
                media: vec![MessageMedia { mime: "image/png".into(), data_base64: "iVBORw0K".into(), label: "fig1.png".into() }],
                ..Default::default()
            },
            ChatMessage { role: "tool".into(), tool_call_id: Some("call_xyz".into()), name: Some("find_literature".into()), content: r#"{"count":3}"#.into(), ..Default::default() },
        ],
        stream: true,
        ..Default::default()
    };
    let chat = convert_request_body(&req, ApiDialect::Chat);
    assert_eq!(chat["messages"][0]["content"][1]["type"], "image_url");
    assert!(chat["messages"][1]["content"].as_str().unwrap().starts_with("[c1] "));

    let resp = convert_request_body(&req, ApiDialect::Responses);
    assert_eq!(resp["input"][0]["content"][1]["type"], "input_image");
    assert!(resp["input"][1]["output"].as_str().unwrap().starts_with("[c1] "));

    let anth = convert_request_body(&req, ApiDialect::Messages);
    assert_eq!(anth["messages"][0]["content"][1]["type"], "image");
    assert_eq!(anth["messages"][0]["content"][1]["source"]["media_type"], "image/png");
    assert!(anth["messages"][0]["content"][2]["content"].as_str().unwrap().starts_with("[c1] "));
}

/// 构造有真实调用与对应回执的计划证据。
fn graph_transcript() -> SharedTranscriptSlot {
    Arc::new(Mutex::new(vec![
        ChatMessage { role: "assistant".into(), tool_calls: vec![litboard_agent::ToolCall {
            id: "call_real_1".into(), function: litboard_agent::ToolFunctionCall {
                name: "build_graph".into(), arguments: "{}".into(),
            }, ..Default::default()
        }], ..Default::default() },
        ChatMessage { role: "tool".into(), tool_call_id: Some("call_real_1".into()), name: Some("build_graph".into()), content: r#"{"nodeCount":2}"#.into(), ..Default::default() },
    ]))
}

/// 注册使用内存调研库和测试会话的工具。
fn workflow_registry(store: SessionStore, http: Arc<dyn litboard_net::HttpClient>, cancel: &CancelToken)
    -> (ToolRegistry, SharedPlanState, SharedGraphSlot) {
    let db = Arc::new(SharedResearchDb::open_in_memory().expect("db"));
    let w1 = ResearchWork { id: "W1".into(), title: "Paper One".into(), year: Some(2024), cited_by: 50, refs: vec!["W2".into()], ..Default::default() };
    let w2 = ResearchWork { id: "W2".into(), title: "Paper Two".into(), year: Some(2023), cited_by: 30, ..Default::default() };
    db.with_db_mut(|d| d.upsert_works(&[w1, w2])).expect("seed");
    let plan_slot: SharedPlanState = Arc::new(Mutex::new(None));
    let graph_slot: SharedGraphSlot = Arc::new(Mutex::new(None));
    let mut reg = ToolRegistry::with_defaults();
    register_research_tools(&mut reg, ResearchToolDeps {
        workspace: Arc::new(WorkspaceSnapshot {
            papers: Vec::new(), notes: Vec::new(), folders: Vec::new(),
            saved_searches: Vec::new(), tag_colors: Default::default(), tag_color_records: Vec::new(),
        }),
        fulltext: None, research_db: db, http: Arc::clone(&http),
        discovery: LiveDiscoveryClient::new(http),
        graph_slot: Arc::clone(&graph_slot), session_store: Some(store.clone()),
        web_search: litboard_agent::WebSearchConfig { enabled: false, api_key: String::new(), base_url: String::new() }, cancel: cancel.clone(),
    });
    register_plan_tools(&mut reg, Arc::clone(&plan_slot), graph_transcript());
    register_session_file_tools(&mut reg, store);
    register_download_tools(&mut reg);
    assert!(research_tool_definitions().len() >= 26);
    (reg, plan_slot, graph_slot)
}

/// 验证计划证据、文件读写边界和引文关系。
fn check_workflow(store: SessionStore, session: &str, http: Arc<dyn litboard_net::HttpClient>, cancel: &CancelToken) {
    let (reg, plan_slot, graph_slot) = workflow_registry(store, http, cancel);
    let mut ledger = ApprovalLedger::default();
    let mut ctx = ToolExecutionContext {
        session_id: session, turn_id: "t1", call_id: "c_test",
        permission_mode: PermissionMode::Full, approvals: &mut ledger, cancel,
    };
    // 1. 伪造证据 ID 必须被拒绝
    let bad_plan = json!({ "goal": "调研", "steps": [{ "id": "s1", "content": "建图", "status": "completed", "evidenceIds": ["c99"] }] });
    assert!(reg.execute("update_research_plan", &bad_plan, &mut ctx).is_err());

    // 2. 使用合法短别名 c1 必须通过并更新 plan_slot
    let ok_plan = json!({ "goal": "调研", "steps": [{ "id": "s1", "content": "建图", "status": "completed", "evidenceIds": ["c1"] }] });
    assert!(reg.execute("update_research_plan", &ok_plan, &mut ctx).is_ok());
    assert!(plan_slot.lock().unwrap().is_some());

    // 3. 会话文件检索与续读
    let ToolOutcome::ReadOnly(found) = reg.execute("search_session_file", &json!({ "file": "notes.txt", "query": "Citation" }), &mut ctx).unwrap() else { panic!() };
    assert_eq!(found["hitCount"], 1);
    assert!(reg.execute("read_session_file", &json!({ "file": "../secret.txt" }), &mut ctx).is_err());

    // 4. 引文图构建与邻居查询
    let ToolOutcome::ReadOnly(g) = reg.execute("build_graph", &json!({ "seedIds": ["W1"] }), &mut ctx).unwrap() else { panic!() };
    assert_eq!(g["nodeCount"], 2);
    assert!(graph_slot.lock().unwrap().is_some());
    let ToolOutcome::ReadOnly(nb) = reg.execute("graph_neighbors", &json!({ "workId": "W1" }), &mut ctx).unwrap() else { panic!() };
    assert_eq!(nb["referencesInGraph"][0], "W2");
}

/// 联验会话、引文图和回环 PDF 下载。
#[test]
fn plan_evidence_validation_session_files_and_graph_tools_work_end_to_end() {
    let root = std::env::temp_dir().join(format!("litboard-p2-test-{}", std::process::id()));
    std::fs::create_dir(&root).expect("独占测试目录");
    let store = SessionStore::at_workspace_root(&root);
    let (entry, _) = store.create("调研闭环测试", "gpt-4o").expect("create");
    store.save_attachment(&entry.id, "notes.txt", b"Line1 Rust\nLine2 Citation Graph\n", "text/plain", "文本").expect("att");
    let http: Arc<dyn litboard_net::HttpClient> = Arc::new(LiveHttpClient::for_llm());
    let cancel = CancelToken::new();
    check_workflow(store, &entry.id, Arc::clone(&http), &cancel);
    let (bad_base, h1) = spawn_bytes_server("text/html", b"<html>login</html>".to_vec());
    assert!(fetch_oa_pdf(http.as_ref(), &format!("{bad_base}/paywall.pdf"), &root, "p1", true, &cancel).is_err());
    let _ = h1.join();

    let (ok_base, h2) = spawn_bytes_server("application/pdf", b"%PDF-1.7\nbody".to_vec());
    let pdf = fetch_oa_pdf(http.as_ref(), &format!("{ok_base}/paper.pdf"), &root, "Rust Paper", true, &cancel).expect("valid pdf");
    assert!(pdf.path.exists());
    let _ = h2.join();
    let _ = std::fs::remove_dir_all(&root);
}
