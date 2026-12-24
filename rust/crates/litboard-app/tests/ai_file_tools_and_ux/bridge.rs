//! 通过应用桥接层验证模型调用、审批和 UTF-8 文件写入。

use super::TempDir;
use litboard_agent::ApiDialect;
use litboard_app::AppState;
use litboard_ui::{AgentAction, UiAction};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

#[test]
/// 验证两组档位静默循环并同步设置。
fn composer_modes_cycle_without_toasts() {
    let dir = TempDir::new("modes");
    let mut app = AppState::open_library(&dir.0.join("cfg"), &dir.0.join("lib")).unwrap();
    for (mode, label) in [("ask", "询问确认"), ("full", "完全访问"), ("auto", "自动批准")] {
        let fx = app.dispatch(UiAction::CycleAgentPermissionMode);
        assert!(fx.toast.is_none());
        assert_eq!(app.settings.permission_mode, mode);
        assert_eq!(app.view.settings.permission_mode, mode);
        assert_eq!(app.view.agent.permission_mode, format!("权限：{label}"));
    }
    for label in ["低", "中", "高", "默认"] {
        let fx = app.dispatch(UiAction::Agent(AgentAction::CycleReasoningEffort));
        assert!(fx.toast.is_none());
        assert_eq!(app.view.agent.reasoning_effort.label(), label);
    }
}

#[test]
/// 删除保留附件，重启和重建索引都不复现。
fn history_recycles_files_and_keeps_other_drafts() {
    let dir = TempDir::new("delete");
    let cfg = dir.0.join("cfg");
    let lib = dir.0.join("lib");
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    let store = litboard_agent::SessionStore::at_workspace_root(&cfg);
    let first = app.view.agent.active_session_id.clone().unwrap();
    store.save_attachment(&first, "读我.txt", b"kept", "text/plain", "").unwrap();
    app.dispatch(UiAction::CreateAgentSession);
    let second = app.view.agent.active_session_id.clone().unwrap();
    app.view.agent.draft_input = "未发送的内容".to_owned();
    app.dispatch(UiAction::Agent(AgentAction::DeleteSessions(vec![first.clone()])));
    assert_eq!(app.view.agent.draft_input, "未发送的内容");
    assert_eq!(app.view.agent.active_session_id.as_ref(), Some(&second));
    assert!(store.read(&first).is_err());
    let trash = store.sessions_root().join("回收站");
    let saved = std::fs::read_dir(trash).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read(saved.join("附件/读我.txt")).unwrap(), b"kept");
    app.dispatch(UiAction::Agent(AgentAction::DeleteSessions(vec![second.clone()])));
    assert_ne!(app.view.agent.active_session_id.as_ref(), Some(&second));
    drop(app);
    let reopened = AppState::open_library(&cfg, &lib).unwrap();
    assert_eq!(reopened.view.agent.sessions.len(), 1);
    let entries = store.rebuild_index().unwrap().sessions;
    assert!(entries.iter().all(|e| e.id != first && e.id != second));
}

#[test]
/// 验证回环流式调用自动创建中文文件。
fn runtime_creates_utf8_file_with_auto_approval() { run_case(false); }

#[test]
/// 验证回环流式调用弹出审批并恢复。
fn runtime_creates_utf8_file_after_user_approval() { run_case(true); }

/// 断言应用运行时把工具返回传回模型。
fn run_case(ask: bool) {
    let dir = TempDir::new("bridge");
    let path = dir.0.join("你好世界.txt");
    let (url, worker) = server(&path);
    let mut app = AppState::with_synthetic_count(1);
    for _ in 0..3 {
        if !ask || app.view.settings.permission_mode == "ask" { break; }
        app.dispatch(UiAction::CycleAgentPermissionMode);
    }
    if ask { assert_eq!(app.view.settings.permission_mode, "ask"); }
    app.configure_agent_provider(url, "test-only", "mock", Some(ApiDialect::Chat));
    app.dispatch(UiAction::SendAgentPrompt("请创建 UTF-8 文件 你好世界.txt".into()));
    assert!(app.view.agent.is_streaming);
    let running = app.view.agent.active_session_id.clone().unwrap();
    let fx = app.dispatch(UiAction::Agent(AgentAction::DeleteSessions(vec![running])));
    assert!(fx.toast.unwrap().contains("停止生成"));
    assert_eq!(complete_turn(&mut app, &path, ask), ask);
    assert_eq!(std::fs::read(&path).unwrap(), "你好世界".as_bytes());
    assert_eq!(app.view.agent.messages.last().unwrap().content, "文件已保存。");
    worker.join().unwrap();
}

/// 驱动事件队列并批准预期的工具调用。
fn complete_turn(app: &mut AppState, path: &Path, ask: bool) -> bool {
    let end = Instant::now() + Duration::from_secs(8);
    let mut approved = false;
    while app.view.agent.is_streaming && Instant::now() < end {
        let _ = app.poll_agent_events();
        if let Some(pending) = app.view.agent.pending_approval.clone() && !approved {
            assert!(ask);
            assert_eq!(pending.tool, "edit_file");
            assert!(!path.exists());
            app.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(pending.id)));
            approved = true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.view.agent.is_streaming, "app did not complete the turn");
    approved
}

/// 模拟工具调用及下一轮正式答复。
fn server(path: &Path) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let args = json!({"path":path, "newText":"你好世界"}).to_string();
    let worker = thread::spawn(move || {
        let mut stream = accept(&listener);
        let first = request(&mut stream);
        for tool in ["search_files", "read_file", "edit_file"] {
            assert!(first["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == tool));
        }
        assert!(first["messages"][0]["content"].as_str().unwrap().contains("revision"));
        reply(stream, json!({"tool_calls":[{"index":0,"id":"edit_e2e",
            "function":{"name":"edit_file","arguments":args}}]}));
        let mut stream = accept(&listener);
        let second = request(&mut stream);
        let messages = second["messages"].as_array().unwrap();
        let result = messages.iter().find(|m| m["role"] == "tool").unwrap();
        let content = result["content"].as_str().unwrap();
        let body = content.split_once("] ").map_or(content, |(_, body)| body);
        let written: Value = serde_json::from_str(body).unwrap();
        assert_eq!(written["ok"], true, "{written}");
        assert_eq!(written["created"], true);
        reply(stream, json!({"content":"文件已保存。"}));
    });
    (url, worker)
}

/// 等待回环连接并限制等待时间。
pub(super) fn accept(listener: &TcpListener) -> TcpStream {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
                return stream;
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < end => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => panic!("{err}"),
        }
    }
}

/// 读取 JSON 请求头和正文。
pub(super) fn request(stream: &mut TcpStream) -> Value {
    let mut reader = BufReader::new(stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" { break; }
        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = rest.trim().parse().unwrap();
        }
    }
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// 发送一段 SSE 增量并关闭连接。
pub(super) fn reply(mut stream: TcpStream, delta: Value) {
    let event = json!({"choices":[{"delta":delta}]});
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\ndata: [DONE]\n\n").unwrap();
}

#[test]
/// 索引提交失败时把已移动的会话放回原处。
fn history_recycle_rolls_back_on_index_failure() {
    let dir = TempDir::new("rollback");
    let store = litboard_agent::SessionStore::at_workspace_root(&dir.0);
    let (first, _) = store.create("first", "mock").unwrap();
    let (second, _) = store.create("second", "mock").unwrap();
    let index = store.index_path();
    std::fs::rename(&index, index.with_extension("json.bak")).unwrap();
    std::fs::create_dir(&index).unwrap();
    let result = store.delete_many(&[first.id.clone(), second.id.clone()]);
    assert!(result.is_err());
    assert_eq!(store.read(&first.id).unwrap().title, "first");
    assert_eq!(store.read(&second.id).unwrap().title, "second");
    assert_eq!(std::fs::read_dir(store.sessions_root().join("回收站")).unwrap().count(), 0);
}
