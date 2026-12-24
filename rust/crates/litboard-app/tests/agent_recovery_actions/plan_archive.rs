//! 桌面压缩、重开和继续计划的回环回归。

use super::{AppState, AgentAction, SessionStore, UiAction, configure, finish, json, loopback, message, reply, workspace};
use litboard_agent::ChatMessage;
use serde_json::Value;

/// 构造同轮调用和已保存的回执。
fn pair(id: &str, name: &str, receipt: Value) -> Vec<ChatMessage> {
    serde_json::from_value(json!([
        {"role":"assistant","turnId":"t","tool_calls":[{"id":id,"function":{"name":name,"arguments":"{}"}}]},
        {"role":"tool","turnId":"t","name":name,"tool_call_id":id,"content":receipt.to_string()}
    ])).unwrap()
}

/// 将计划放在压缩边界的前侧或后侧。
fn history(whole: bool) -> Vec<ChatMessage> {
    let mut messages = vec![message("user", "原始问题"), message("assistant", &"hidden old text ".repeat(8000))];
    messages.extend(pair("real_search", "search_library", json!({"count":1})));
    if !whole { messages.push(message("user", "制定计划")); }
    let plan = json!({"goal":"复核","steps":[
        {"id":"search","content":"检索","status":"completed","evidenceCallIds":["real_search"]},
        {"id":"missing","content":"补充","status":"blocked"},
        {"id":"wait","content":"等待","dependsOn":["missing"]},
        {"id":"ready","content":"复核","dependsOn":["search"]}
    ]});
    messages.extend(pair("plan_call", "update_research_plan", json!({"ok":true,"plan":plan})));
    if whole { messages.extend([message("user", "补充"), message("assistant", "补充回复")]); }
    messages.extend([message("user", "近期问题"), message("assistant", "近期回答")]);
    messages
}

/// 重开隔离工作区并选择原会话。
fn open(path: &std::path::Path, id: &str) -> AppState {
    let mut app = AppState::open_library(path, path).unwrap();
    app.dispatch(UiAction::SelectAgentSession(id.into()));
    app
}

/// 通过桌面动作触发实际压缩并重开。
fn compact(automatic: bool, whole: bool) {
    let root = workspace();
    let store = SessionStore::at_workspace_root(root.path());
    let (entry, mut doc) = store.create("plan", "mock").unwrap();
    doc.messages = history(whole);
    store.commit(&entry.id, doc).unwrap();
    let mut app = open(root.path(), &entry.id);
    assert_eq!(app.view.agent.plan.as_ref().unwrap().next_step().unwrap().id, "ready");
    if automatic { auto(&mut app); }
    else { app.dispatch(UiAction::Agent(AgentAction::CompactContext)); }
    drop(app);
    let saved = store.read(&entry.id).unwrap();
    assert_eq!(store.list().unwrap().len(), 2);
    assert!(saved.messages[0].content.starts_with("### 上下文压缩摘要"));
    assert!(!saved.messages.iter().any(|m| m.tool_call_id.as_deref() == Some("real_search")));
    assert_eq!(saved.messages.iter().any(|m| m.tool_call_id.as_deref() == Some("plan_call")), !whole);
    let mut app = open(root.path(), &entry.id);
    let plan = app.view.agent.plan.as_ref().expect("重开后计划丢失");
    assert_eq!(plan.steps[0].status, "completed");
    assert_eq!(plan.next_step().unwrap().id, "ready");
    resume(&mut app);
}

/// 通过设置阈值触发自动压缩。
fn auto(app: &mut AppState) {
    app.view.settings.auto_compact = true;
    app.view.settings.context_tokens = "30000".into();
    app.view.settings.max_output_tokens = "2048".into();
    let (base, server) = loopback(vec![vec![reply("ok")]]);
    configure(app, base, "auto");
    app.dispatch(UiAction::SendAgentPrompt("新问题".into()));
    finish(app);
    server.join().unwrap();
}

/// 检查继续提示及实际模型请求。
fn resume(app: &mut AppState) {
    let read = json!({"choices":[{"delta":{"tool_calls":[{
        "index":0,"id":"read_plan","type":"function","function":{"name":"read_research_plan","arguments":"{}"}
    }]}}]});
    let (base, server) = loopback(vec![vec![read], vec![reply("ok")]]);
    configure(app, base, "auto");
    app.dispatch(UiAction::Agent(AgentAction::ResumeResearchPlan));
    finish(app);
    let mut requests = server.join().unwrap();
    let body = requests.remove(0);
    let messages = body["messages"].as_array().unwrap();
    let prompt = messages.last().unwrap()["content"].as_str().unwrap();
    assert!(prompt.contains("ready") && !prompt.contains("wait"));
    assert!(!body.to_string().contains(&"hidden old text ".repeat(50)));
    assert!(!messages.iter().any(|m| m["tool_call_id"] == "real_search"));
    let read = requests[0]["messages"].as_array().unwrap().iter().find(|m| m["tool_call_id"] == "read_plan").unwrap();
    let content = read["content"].as_str().unwrap();
    let plan: Value = serde_json::from_str(&content[content.find('{').unwrap()..]).unwrap();
    assert_eq!(plan["steps"][0]["status"], "completed");
    assert_eq!(plan["steps"][0]["evidenceCallIds"], json!(["real_search"]));
}

/// 手动归档整份计划。
#[test]
fn manual_whole() { compact(false, true); }

/// 手动仅归档前置证据。
#[test]
fn manual_evidence() { compact(false, false); }

/// 自动归档整份计划。
#[test]
fn auto_whole() { compact(true, true); }
