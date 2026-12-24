//! 从实际请求窗口到存档调用身份的计划回归。

use super::{Temp, pair};
use litboard_agent::{AgentRuntime, AgentRuntimeConfig, AgentToolSet, ApiDialect, ChatMessage, PermissionMode, ProviderConfig, RequestBudget, RetryPolicy, SessionStore, ToolRegistry};
use litboard_agent::plan::{PlanStepStatus, register_session_plan_tools, restore_plan};
use litboard_net::{CancelToken, MockHttpClient, SseStream, SystemClock};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// 窗口裁剪改变编号时仍记录真实调用。
#[test]
fn binds_visible_alias_and_restores_the_original_call() {
    let tmp = Temp::new();
    let store = SessionStore::at_workspace_root(&tmp.0);
    let (session, _) = store.create("plan", "mock").unwrap();
    let mut history = vec![user("历史"), user(&"earlier context ".repeat(10_000))];
    history.extend(pair("old_call", "search_library", json!({"count":1})));
    let older_end = history.len();
    history.push(user("当前请求"));
    history.extend(pair("current_call", "search_library", json!({"count":1})));
    let (http, outcome) = run(store, &session.id, &history);
    let recorded = http.recorded_requests();
    let request: Value = serde_json::from_slice(recorded[0].body.as_deref().unwrap()).unwrap();
    let wire = request["messages"].as_array().unwrap().iter().find(|m| m["role"] == "tool").unwrap();
    assert_eq!(wire["tool_call_id"], "current_call");
    assert!(wire["content"].as_str().unwrap().starts_with("[c1] "));
    history.extend(outcome.generated_messages);
    let plan = restore_plan(&history).unwrap();
    assert_eq!(plan.steps[0].evidence_call_ids, ["current_call"]);
    assert_eq!(plan.steps[0].evidence_ids, ["c2"]);
    let sliced = restore_plan(&history[older_end..]).unwrap();
    assert_eq!(sliced.steps[0].evidence_call_ids, ["current_call"]);
    assert_eq!(sliced.steps[0].evidence_ids, ["c1"]);
    history.drain(older_end + 1..older_end + 3);
    assert_eq!(restore_plan(&history).unwrap().steps[0].status, PlanStepStatus::Blocked);
}

/// 准备计划工具与两次离线模型响应。
fn run(store: SessionStore, session: &str, history: &[ChatMessage]) -> (MockHttpClient, litboard_agent::AgentTurnOutcome) {
    let transcript = Arc::new(Mutex::new(history.to_vec()));
    let plan = Arc::new(Mutex::new(None));
    let mut registry = ToolRegistry::default();
    register_session_plan_tools(&mut registry, Arc::clone(&plan), Arc::clone(&transcript), store);
    let tools = AgentToolSet { registry: &registry, definitions: &[], plan_slot: Some(plan), transcript_slot: Some(transcript), graph_slot: None };
    let proposal = json!({"goal":"检索","steps":[{"content":"核验检索","status":"completed","evidenceCallIds":["[c1]"]}]});
    let http = MockHttpClient::default();
    respond(&http, json!({"tool_calls":[{"index":0,"id":"plan_call","function":{
        "name":"update_research_plan","arguments":proposal.to_string()
    }}]}));
    respond(&http, json!({"content":"done"}));
    let config = AgentRuntimeConfig { session_id: session.into(), turn_id: "new-turn".into(), model: "mock".into(),
        provider: ProviderConfig { base_url: "http://127.0.0.1".into(), api_key: "test".into(),
            explicit_dialect: Some(ApiDialect::Chat), user_agent: "isolated-test".into() },
        reasoning_effort: None, permission_mode: PermissionMode::Full, budget: RequestBudget::from_limits(30_000, 2048),
        retry: RetryPolicy::default(), system_prompt: "test".into() };
    let outcome = AgentRuntime::new(http.clone(), Arc::new(SystemClock)).run_turn(&config, history, tools, &CancelToken::new(),
        &mut |_| {}, &mut |_, _, _, _| panic!("unexpected approval")).unwrap();
    (http, outcome)
}

/// 构造用户消息。
fn user(content: &str) -> ChatMessage { ChatMessage { role: "user".into(), content: content.into(), ..Default::default() } }

/// 提供预设 SSE 结果。
fn respond(http: &MockHttpClient, delta: Value) {
    http.push_stream(Ok(SseStream { status: 200, headers: Default::default(), lines: vec![
        format!("data: {}", json!({"choices":[{"delta":delta}]})), "data: [DONE]".into()
    ] }));
}
