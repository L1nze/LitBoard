//! 强制退出后恢复只读回执并拦截写操作重放。

use super::{AgentAction, AgentMessageAction, reply, run_action};
use super::stub::{click_label, configure, finish, has_label, key, loopback, message, wait_for, workspace};
use litboard_agent::SessionStore;
use litboard_app::{AppState, LitBoardApp};
use litboard_ui::UiAction;
use std::net::TcpListener;
use serde_json::{Value, json};
use std::process::{Child, Command};

/// 测试失败时同样结束隔离子进程。
struct CrashChild(Child);
impl Drop for CrashChild {
    /// 回收仍在工作的测试进程。
    fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); }
}

/// 构造需要权限的合成文件写入。
fn proposed_write(index: usize, id: &str) -> Value {
    json!({"index":index,"id":id,"type":"function","function":{"name":"edit_file", "arguments":json!({
        "useSessionFolder":true,"fileName":"should-not-exist.md","newText":"synthetic write"
    }).to_string()}})
}

/// 实际发送合成工具调用。
fn tool_batch(calls: Vec<Value>) -> Value {
    json!({"choices":[{"delta":{"content":"Saved assistant text", "tool_calls":calls}}]})
}

/// 从历史气泡发起编辑、重新生成或错误重试。
fn restart(app: &mut AppState, role: &str) {
    let origin = key(app, 0);
    let last = key(app, 1);
    let action = match role {
        "user" => {
            run_action(app, AgentMessageAction::BeginEdit(origin.clone()));
            AgentMessageAction::Resend(origin, "edited question".into())
        }
        "assistant" => AgentMessageAction::Regenerate(last),
        "error" => AgentMessageAction::Retry(last),
        _ => unreachable!(),
    };
    let fx = run_action(app, action);
    assert!(app.view.agent.is_streaming, "{:?}", fx.toast);
}

/// 拒绝所有新审批并记录实际申请的调用。
fn reject_requests(app: &mut AppState) -> Vec<String> {
    let mut requested = Vec::new();
    wait_for(|| {
        app.poll_agent_events();
        if let Some(approval) = app.view.agent.pending_approval.clone() {
            requested.push(approval.tool);
            app.dispatch(UiAction::Agent(AgentAction::DenyToolCall(approval.id)));
        }
        (!app.view.agent.is_streaming).then_some(())
    });
    requested
}

/// 检查新回合重新审批，错误重试无回执仍只读。
fn verify_restart(role: &str) {
    let root = workspace();
    let store = SessionStore::at_workspace_root(root.path());
    let (entry, mut doc) = store.create("history", "mock").unwrap();
    doc.messages = vec![message("user", "question"), message(if role == "error" { "error" } else { "assistant" }, "old")];
    store.commit(&entry.id, doc).unwrap();
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    app.dispatch(UiAction::SelectAgentSession(entry.id.clone()));
    let (base, server) = loopback(vec![vec![tool_batch(vec![proposed_write(0, "attempt")])], vec![reply("end")]]);
    let retry = role == "error";
    configure(&mut app, base, if retry { "full" } else { "ask" });
    restart(&mut app, role);
    let requested = reject_requests(&mut app);
    let sent = server.join().unwrap();
    assert_eq!(sent[0].to_string().contains("历史回复重试"), retry);
    assert_eq!(sent[1].to_string().contains("历史回复重试仅执行只读操作"), retry);
    if retry { assert!(requested.is_empty()); } else { assert_eq!(requested, ["edit_file"]); }
    assert!(!store.sessions_root().join(&entry.dir).join("should-not-exist.md").exists());
}

/// 编辑重发遵循当前审批档位。
#[test]
fn edited_turn_requests_fresh_approval() { verify_restart("user"); }

/// 重新生成不能跳过当前审批。
#[test]
fn regenerated_turn_requests_fresh_approval() { verify_restart("assistant"); }

/// 无回执的错误重试不能重放写入。
#[test]
fn retry_without_receipts_is_read_only() { verify_restart("error"); }

/// 启动执行到一半的真实桌面轮次。
fn child(root: &std::path::Path, sid: &str, base: &str) -> CrashChild {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash::crash_worker_entry", "--ignored", "--nocapture"])
        .env("LITBOARD_CRASH_TEST_ROOT", root).env("LITBOARD_CRASH_TEST_SESSION", sid)
        .env("LITBOARD_CRASH_TEST_LOOPBACK", base).spawn().unwrap();
    CrashChild(child)
}

/// 运行实际后台任务直到由父测试强制终止。
#[test]
#[ignore = "仅供强制退出回归测试的子进程调用"]
fn crash_worker_entry() {
    let Some(root) = std::env::var_os("LITBOARD_CRASH_TEST_ROOT") else { return };
    let root = std::path::Path::new(&root);
    let sid = std::env::var("LITBOARD_CRASH_TEST_SESSION").unwrap();
    let base = std::env::var("LITBOARD_CRASH_TEST_LOOPBACK").unwrap();
    assert!(base.starts_with("http://127.0.0.1:"));
    let mut app = AppState::open_library(root, root).unwrap();
    app.dispatch(UiAction::SelectAgentSession(sid));
    configure(&mut app, base, "ask");
    app.dispatch(UiAction::SendAgentPrompt("original attempt".into()));
    wait_for(|| { app.poll_agent_events(); None::<()> });
}

/// 先读工具后停在写审批，再强制退出。
fn stop_during_write(store: &SessionStore, root: &std::path::Path, sid: &str) {
    let read = json!({"index":0,"id":"read-id","type":"function","function":{"name":"list_folders_and_tags","arguments":"{}"}});
    let (base, server) = loopback(vec![vec![tool_batch(vec![read, proposed_write(1, "unknown-write")])]]);
    let mut process = child(root, sid, &base);
    let during = wait_for(|| {
        let doc = store.read(sid).unwrap();
        (doc.streaming && doc.checkpoint_phase == "before_tool"
            && doc.messages.iter().any(|m| m.tool_call_id.as_deref() == Some("read-id"))).then_some(doc)
    });
    assert!(during.messages.iter().any(|m| m.content.contains("Saved assistant text")));
    assert!(!during.messages.iter().any(|m| m.tool_call_id.as_deref() == Some("unknown-write")));
    assert!(store.try_run_lock(sid).is_err());
    process.0.kill().unwrap();
    assert!(!process.0.wait().unwrap().success());
    assert_eq!(server.join().unwrap().len(), 1);
}

/// 在第一条模型回复前强制退出并恢复。
#[test]
fn forced_exit_before_model_reply_preserves_the_prompt() {
    let root = workspace();
    let store = SessionStore::at_workspace_root(root.path());
    let (entry, _) = store.create("waiting", "mock").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut process = child(root.path(), &entry.id, &format!("http://{}", listener.local_addr().unwrap()));
    let checkpoint = wait_for(|| {
        let doc = store.read(&entry.id).unwrap();
        (doc.streaming && doc.checkpoint_phase == "turn_start").then_some(doc)
    });
    assert_eq!(checkpoint.messages.len(), 1);
    process.0.kill().unwrap();
    assert!(!process.0.wait().unwrap().success());
    let mut app = AppState::open_library(root.path(), root.path()).unwrap();
    app.dispatch(UiAction::SelectAgentSession(entry.id.clone()));
    assert_eq!(app.view.agent.messages[0].content, "original attempt");
    assert_eq!(app.view.agent.messages[1].role, "error");
    assert!(!store.read(&entry.id).unwrap().streaming);
}

/// 打开中断会话后验证恢复与重试结果。
#[test]
fn forced_exit_recovers_receipts_and_retry_cannot_repeat_writes() {
    let root = workspace();
    let store = SessionStore::at_workspace_root(root.path());
    let (entry, _) = store.create("interruption", "mock").unwrap();
    stop_during_write(&store, root.path(), &entry.id);
    let mut board = LitBoardApp::open_library(root.path(), root.path()).unwrap();
    board.state.dispatch(UiAction::SelectAgentSession(entry.id.clone()));
    let saved = store.read(&entry.id).unwrap();
    assert!(!saved.streaming);
    assert_eq!(saved.checkpoint_phase, "interrupted");
    assert_eq!(saved.messages.iter().filter(|m| m.role == "tool").count(), 2);
    assert_eq!(saved.messages.last().unwrap().role, "error");
    assert!(board.state.view.agent.messages[1].tool_calls.iter().any(|m| m.interrupted));
    assert!(has_label(&mut board, &["重试", "Retry"]));
    board.state.dispatch(UiAction::SelectAgentSession(entry.id.clone()));
    assert_eq!(store.read(&entry.id).unwrap(), saved);
    retry_without_write(&mut board, &store, &entry.id);
    assert!(!store.sessions_root().join(&entry.dir).join("should-not-exist.md").exists());
}

/// 保留回执继续，并拒绝模型再次提出的写入。
fn retry_without_write(board: &mut LitBoardApp, store: &SessionStore, sid: &str) {
    let (base, server) = loopback(vec![vec![tool_batch(vec![proposed_write(0, "replayed-write")])], vec![reply("continued")]]);
    configure(&mut board.state, base, "full");
    click_label(board, &["重试", "Retry"]);
    finish(&mut board.state);
    let requests = server.join().unwrap();
    let initial = requests[0].to_string();
    assert!(initial.contains("read-id") && initial.contains("unknown-write") && initial.contains("结果未确认"));
    assert!(requests[1].to_string().contains("历史回复重试仅执行只读操作"));
    let doc = store.read(sid).unwrap();
    assert_eq!(doc.messages.iter().filter(|m| m.role == "user").count(), 1);
    assert_eq!(doc.messages.last().unwrap().content, "continued");
}
