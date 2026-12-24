//! 会话恢复、计划隔离与消息分叉的桌面入口回归。
use litboard_agent::{ChatMessage, SessionStore, ToolCall, ToolFunctionCall};
use litboard_app::AppState;
use litboard_ui::{AgentAction, UiAction};
use serde_json::json;

/// 构造指定角色和正文的会话消息。
fn message(role: &str, content: &str) -> ChatMessage {
    ChatMessage { role: role.into(), content: content.into(), ..Default::default() }
}

/// 构造助手发起指定工具调用的消息。
fn tool_call(id: &str, name: &str) -> ChatMessage {
    ChatMessage {
        role: "assistant".into(),
        tool_calls: vec![ToolCall {
            id: id.into(), kind: "function".into(),
            function: ToolFunctionCall { name: name.into(), arguments: "{}".into() },
        }],
        ..Default::default()
    }
}

/// 构造与调用标识关联的工具结果消息。
fn tool_result(id: &str, name: &str, content: String) -> ChatMessage {
    ChatMessage {
        role: "tool".into(), name: Some(name.into()), tool_call_id: Some(id.into()),
        content, ..Default::default()
    }
}

/// 分叉按展示气泡映射回原始消息次序，不能截错轮次。
#[test]
fn fork_message_uses_real_history_index() {
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::at_workspace_root(dir.path());
    let (entry, mut doc) = store.create("branch test", "mock").unwrap();
    doc.messages = vec![
        message("user", "first question"), tool_call("call1", "search_library"),
        tool_result("call1", "search_library", json!({"ok":true}).to_string()),
        message("assistant", "first reply"), message("user", "second question"),
        message("assistant", "second reply"),
    ];
    store.commit(&entry.id, doc).unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::SelectAgentSession(entry.id));
    assert_eq!(app.view.agent.messages.len(), 4);
    app.dispatch(UiAction::Agent(AgentAction::ForkSessionAt(3)));
    let fork = store.read(app.view.agent.active_session_id.as_deref().unwrap()).unwrap();
    assert_eq!(fork.forked_from.unwrap().message_index, 5);
    assert_eq!(fork.messages.last().unwrap().content, "second reply");
}

/// 切换会话不会将未发送附件或输入误交给另一会话。
#[test]
fn unsent_reference_and_draft_stay_in_their_session() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("reference.txt");
    std::fs::write(&source, b"synthetic reference").unwrap();
    let store = SessionStore::at_workspace_root(dir.path());
    let (first, _) = store.create("first", "mock").unwrap();
    let (other, _) = store.create("other", "mock").unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::SelectAgentSession(first.id.clone()));
    app.view.agent.draft_input = "first draft".into();
    app.dispatch(UiAction::AttachAgentPaths(vec![source.to_string_lossy().into_owned()]));
    assert_eq!(app.view.agent.pending_attachments.len(), 1);
    app.dispatch(UiAction::SelectAgentSession(other.id));
    assert!(app.view.agent.pending_attachments.is_empty());
    assert!(app.view.agent.draft_input.is_empty());
    app.dispatch(UiAction::SelectAgentSession(first.id));
    assert_eq!(app.view.agent.pending_attachments[0].name, "reference.txt");
    assert_eq!(app.view.agent.draft_input, "first draft");
}

/// 已保存的计划在重开后恢复，并且切换会话不会串用计划。
#[test]
fn persisted_plan_restores_and_stays_in_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::at_workspace_root(dir.path());
    let (planned, mut doc) = store.create("planned", "mock").unwrap();
    let plan = json!({"goal":"old goal","steps":[{"id":"s1","content":"search","status":"pending"}]});
    doc.messages = vec![message("user", "start plan"), tool_call("plan1", "update_research_plan"),
        tool_result("plan1", "update_research_plan", json!({"ok":true,"plan":plan}).to_string()),
        message("assistant", "continue later")];
    store.commit(&planned.id, doc).unwrap();
    let (other, _) = store.create("other", "mock").unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::SelectAgentSession(planned.id.clone()));
    assert_eq!(app.view.agent.plan.as_ref().unwrap().goal, "old goal");
    app.dispatch(UiAction::SelectAgentSession(other.id));
    assert!(app.view.agent.plan.is_none());
    app.dispatch(UiAction::SelectAgentSession(planned.id));
    assert_eq!(app.view.agent.plan.as_ref().unwrap().goal, "old goal");
}
