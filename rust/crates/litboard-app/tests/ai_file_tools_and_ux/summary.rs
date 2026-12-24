//! 离线模型桩验证总结保存意图、审批、目标固定和真实回执。

use super::{TempDir, bridge::{accept, reply, request}};
use litboard_agent::{ApiDialect, SessionStore};
use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_ui::ai_state::{AgentMessageAction, AgentMessageKey, AgentSaveDestination};
use litboard_ui::{AgentAction, AgentApprovalView, UiAction};
use serde_json::{Value, json};
use std::{fs, net::TcpListener, thread, time::{Duration, Instant}};
/// 普通精读在完全访问下也必须先展示总结。
#[test]
fn summary_without_save_intent_does_not_write() {
    let (root, mut app) = fixture();
    select(&mut app, "p1");
    let file = root.0.join("model-invented.md");
    let receipt = begin(&mut app, "请精读这篇论文", "unsolicited", json!({"path":file,"paperId":"p1","approved":true,"newText":"正文"}));
    finish(&mut app);
    let value = receipt.join().unwrap();
    assert_eq!(value["ok"], false);
    assert!(value["error"].as_str().unwrap().contains("展示"));
    assert!(!file.exists());
    assert!(papers(&root)[0].attachments.is_empty());
    assert!(app.view.agent.messages.last().unwrap().content.ends_with("是否保存？"));
}

/// 审批显示的论文保持固定，重名另存且回执可解析。
#[test]
fn approved_summary_is_linked_to_the_frozen_paper() {
    let (root, mut app) = fixture();
    for (call, expected) in [("save1", "论文总结.md"), ("save2", "论文总结 (2).md")] {
        select(&mut app, "p1");
        let receipt = begin(&mut app, "请精读这篇论文并把总结保存为附件", call, json!({"paperId":"p1","newText":call}));
        let pending = wait_for_approval(&mut app);
        assert!(pending.summary.contains("First paper"));
        assert!(pending.summary.contains(expected));
        select(&mut app, "p2");
        app.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(pending.id)));
        finish(&mut app);
        let value = receipt.join().unwrap();
        assert_eq!(value["paperId"], "p1");
        assert_eq!(value["fileName"], expected);
        let store = SessionStore::at_workspace_root(&root.0);
        let sid = app.view.agent.active_session_id.as_deref().unwrap();
        let id = value["openLink"].as_str().unwrap().rsplit('/').next().unwrap();
        assert!(matches!(store.registered_output(sid, id).unwrap(), litboard_agent::file_tools::session_links::RegisteredOutput::Item { paper_id, attachment_id }
            if paper_id == "p1" && value["attachmentId"] == attachment_id));
        let papers = papers(&root);
        let saved = papers[0].attachments.iter().find(|a| a.file_name == expected).unwrap();
        assert_eq!(fs::read_to_string(&saved.path).unwrap(), call);
        assert!(papers[1].attachments.is_empty());
    }
}

/// 无目标时询问位置，取消和拒绝均不写盘。
#[test]
fn save_location_and_approval_cancel_have_no_side_effects() {
    let (root, mut app) = fixture();
    let bogus = root.0.join("model-only.md");
    for (call, deny_after_choice) in [("cancel", false), ("denied", true), ("saved", false)] {
        let receipt = begin(&mut app, "请保存调研报告", call, json!({"path":bogus,"newText":"正文"}));
        let pending = wait_for_approval(&mut app);
        assert_eq!(pending.tool, "choose_save_location");
        if call == "cancel" {
            app.dispatch(UiAction::Agent(AgentAction::SaveDestination(pending.id, AgentSaveDestination::Cancel)));
        } else {
            app.dispatch(UiAction::Agent(AgentAction::SaveDestination(pending.id, AgentSaveDestination::Session)));
            let approval = wait_for_approval(&mut app);
            assert!(approval.summary.contains("调研报告.md"));
            let action = if deny_after_choice { AgentAction::DenyToolCall(approval.id) } else { AgentAction::ApproveToolCall(approval.id) };
            app.dispatch(UiAction::Agent(action));
        }
        finish(&mut app);
        let value = receipt.join().unwrap();
        assert_eq!(value["saved"], call == "saved");
        if call == "saved" { assert!(value["openLink"].as_str().unwrap().starts_with("litboard://open/output/")); }
        assert!(!bogus.exists());
    }
    let store = SessionStore::at_workspace_root(&root.0);
    let sid = app.view.agent.active_session_id.as_deref().unwrap();
    assert_eq!(store.read(sid).unwrap().file_outputs.len(), 1);
}

/// 审批后已出现同名文件时不覆盖或悄悄改名。
#[test]
fn selected_directory_cannot_redirect_a_frozen_file() {
    let (root, mut app) = fixture();
    let receipt = begin(&mut app, "请保存调研报告", "race", json!({"newText":"正文"}));
    let pending = wait_for_approval(&mut app);
    app.dispatch(UiAction::Agent(AgentAction::SaveDestination(pending.id.clone(), AgentSaveDestination::Browse)));
    app.dispatch(UiAction::Agent(AgentAction::SaveDestination(pending.id, AgentSaveDestination::Selected(root.0.clone()))));
    let pending = wait_for_approval(&mut app);
    let path = root.0.join("调研报告.md");
    fs::write(&path, "concurrent write").unwrap();
    app.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(pending.id)));
    finish(&mut app);
    assert_eq!(receipt.join().unwrap()["ok"], false);
    assert_eq!(fs::read_to_string(path).unwrap(), "concurrent write");
    assert!(!root.0.join("调研报告 (2).md").exists());
}

/// 重开后重新生成历史回答不重复落盘。
#[test]
fn regeneration_after_reopen_does_not_repeat_summary_write() {
    let (root, mut app) = fixture();
    select(&mut app, "p1");
    let args = json!({"paperId":"p1","newText":"正文"});
    let stored = begin(&mut app, "请将这篇论文的总结保存为附件", "saved_once", args.clone());
    let pending = wait_for_approval(&mut app);
    app.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(pending.id)));
    finish(&mut app);
    assert_eq!(stored.join().unwrap()["saved"], true);
    let sid = app.view.agent.active_session_id.clone().unwrap();
    drop(app);
    let mut app = AppState::open_library(&root.0, &root.0).unwrap();
    app.dispatch(UiAction::SelectAgentSession(sid.clone()));
    let actions = &app.view.agent.message_actions;
    let key = AgentMessageKey { session_id: sid, index: *actions.indices.iter().flatten().last().unwrap(), revision: actions.revision };
    let (base, repeated) = server("replayed", args);
    configure(&mut app, base);
    app.dispatch(UiAction::Agent(AgentAction::Message(AgentMessageAction::Regenerate(key))));
    finish(&mut app);
    assert_eq!(repeated.join().unwrap()["ok"], false);
    assert_eq!(papers(&root)[0].attachments.len(), 1);
}

/// 重开计划后继续首个依赖就绪的未完成步骤。
#[test]
fn reopened_plan_resumes_the_ready_step() {
    let (root, mut app) = fixture();
    let store = SessionStore::at_workspace_root(&root.0);
    let sid = app.view.agent.active_session_id.clone().unwrap();
    let mut doc = store.read(&sid).unwrap();
    let plan = json!({"goal":"恢复试验","steps":[
        {"id":"missing","content":"核查缺失附件","status":"blocked"},
        {"id":"wait_on_missing","content":"等待核查","status":"pending","dependsOn":["missing"]},
        {"id":"ready_step","content":"检索参考文献","status":"pending","note":"检索未执行"}
    ]});
    doc.messages = plan_history(plan);
    store.commit(&sid, doc).unwrap();
    drop(app);
    app = AppState::open_library(&root.0, &root.0).unwrap();
    app.dispatch(UiAction::SelectAgentSession(sid));
    let plan = app.view.agent.plan.as_ref().unwrap();
    assert_eq!(plan.steps[1].depends_on, ["missing"]);
    assert_eq!(plan.steps[2].note, "检索未执行");
    let (base, received) = resume_server();
    configure(&mut app, base);
    app.dispatch(UiAction::Agent(AgentAction::ResumeResearchPlan));
    finish(&mut app);
    let text = received.join().unwrap();
    assert!(text.contains("ready_step"));
    assert!(!text.contains("wait_on_missing"));
}

/// 构造带成功计划回执的会话历史。
fn plan_history(plan: Value) -> Vec<litboard_agent::ChatMessage> {
    let receipt = json!({"ok":true,"plan":plan});
    serde_json::from_value(json!([
        {"role":"user","content":"安排调研"},
        {"role":"assistant","tool_calls":[{"id":"plan1","function":{"name":"update_research_plan","arguments":"{}"}}]},
        {"role":"tool","name":"update_research_plan","tool_call_id":"plan1","content":receipt.to_string()},
        {"role":"assistant","content":"计划已记录"}
    ])).unwrap()
}

/// 从离线模型桩取实际继续计划消息。
fn resume_server() -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let mut socket = accept(&listener);
        let body = request(&mut socket);
        let text = body["messages"].as_array().unwrap().iter().rev().find(|m| m["role"] == "user").unwrap()["content"]
            .as_str().unwrap().to_owned();
        reply(socket, json!({"content":"已继续执行"}));
        text
    });
    (base, worker)
}

/// 明确指定文献身份时拒绝模型改投另一篇。
#[test]
fn explicit_paper_id_beats_model_and_view_selection() {
    let (root, mut app) = fixture();
    select(&mut app, "p2");
    let request = "请将总结保存为论文 p1 的附件";
    let conflict = begin(&mut app, request, "conflict", json!({"paperId":"p2","newText":"错误目标"}));
    finish(&mut app);
    assert_eq!(conflict.join().unwrap()["ok"], false);
    let approved = begin(&mut app, request, "fixed", json!({"newText":"原文"}));
    let pending = wait_for_approval(&mut app);
    assert!(pending.summary.contains("First paper"));
    app.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(pending.id)));
    finish(&mut app);
    assert_eq!(approved.join().unwrap()["paperId"], "p1");
    assert_eq!(papers(&root)[0].attachments.len(), 1);
    assert!(papers(&root)[1].attachments.is_empty());
}

/// 同意保存上一份答复时保留原文并移除询问。
#[test]
fn accepting_offer_copies_the_original_reply() {
    let (root, mut app) = fixture();
    let initial = begin(&mut app, "请精读这篇论文", "unsolicited", json!({"newText":"无权写入"}));
    finish(&mut app);
    assert_eq!(initial.join().unwrap()["ok"], false);
    let saved = begin(&mut app, "可以", "accept", json!({"newText":"模型改写"}));
    let choice = wait_for_approval(&mut app);
    assert_eq!(choice.tool, "choose_save_location");
    app.dispatch(UiAction::Agent(AgentAction::SaveDestination(choice.id, AgentSaveDestination::Session)));
    let pending = wait_for_approval(&mut app);
    app.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(pending.id)));
    finish(&mut app);
    let value = saved.join().unwrap();
    assert_eq!(value["saved"], true);
    let path = value["path"].as_str().unwrap();
    assert!(std::path::Path::new(path).starts_with(&root.0));
    assert_eq!(fs::read_to_string(path).unwrap(), "合成精读正文。".repeat(25));
}
/// 创建两篇文献和独立临时资料库。
fn fixture() -> (TempDir, AppState) {
    let dir = TempDir::new("summary");
    let mut svc = WorkspaceService::open(&dir.0, &dir.0).unwrap();
    svc.replace_all(serde_json::from_value(json!({"papers":[{"id":"p1","title":"First paper"},{"id":"p2","title":"Second paper"}]})).unwrap()).unwrap();
    drop(svc);
    let app = AppState::open_library(&dir.0, &dir.0).unwrap();
    (dir, app)
}

/// 从 SQLite 重新读取实际提交的文献。
fn papers(root: &TempDir) -> Vec<litboard_model::PaperSnapshot> {
    WorkspaceService::open(&root.0, &root.0).unwrap().workspace().papers.clone()
}

/// 在当前 UI 切换文献选择。
fn select(app: &mut AppState, id: &str) { app.dispatch(UiAction::SelectPaper(Some(litboard_types::PaperId::new(id).unwrap()))); }

/// 以完全访问档位验证额外的保存意图保护。
fn configure(app: &mut AppState, url: String) {
    for _ in 0..3 {
        if app.view.settings.permission_mode == "full" { break; }
        app.dispatch(UiAction::CycleAgentPermissionMode);
    }
    app.configure_agent_provider(url, "isolated", "mock", Some(ApiDialect::Chat));
}

/// 发起用户轮并返回模型端所见回执。
fn begin(app: &mut AppState, prompt: &str, call: &str, args: Value) -> thread::JoinHandle<Value> {
    let (url, worker) = server(call, args);
    configure(app, url);
    app.dispatch(UiAction::SendAgentPrompt(prompt.into()));
    worker
}

/// 回环桩发起文件写入并读取实际结果。
fn server(call: &str, args: Value) -> (String, thread::JoinHandle<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let call = call.to_owned();
    let worker = thread::spawn(move || {
        let mut socket = accept(&listener);
        let _ = request(&mut socket);
        reply(socket, json!({"tool_calls":[{"index":0,"id":call,"function":{
            "name":"edit_file","arguments":args.to_string()
        }}]}));
        let mut socket = accept(&listener);
        let body = request(&mut socket);
        let item = body["messages"].as_array().unwrap().iter().rev().find(|m| m["role"] == "tool").unwrap();
        let (_, content) = item["content"].as_str().unwrap().split_once("] ").unwrap();
        let value = serde_json::from_str(content).unwrap();
        let answer = if call == "unsolicited" { "合成精读正文。".repeat(25) } else { "合成总结".to_owned() };
        reply(socket, json!({"content":answer}));
        value
    });
    (url, worker)
}

/// 等待预期审批卡进入界面。
fn wait_for_approval(app: &mut AppState) -> AgentApprovalView {
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        app.poll_agent_events();
        if let Some(approval) = &app.view.agent.pending_approval { return approval.clone(); }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("expected save approval: {} {:?}", app.view.agent.status_text, app.view.agent.messages.last());
}

/// 消费模型流和最终会话检查点。
fn finish(app: &mut AppState) {
    let end = Instant::now() + Duration::from_secs(8);
    while app.view.agent.is_streaming && Instant::now() < end {
        app.poll_agent_events();
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.view.agent.is_streaming);
}
