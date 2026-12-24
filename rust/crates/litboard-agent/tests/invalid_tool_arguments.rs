//! 用离线模型和计数桩验证坏参数的拒绝与恢复。

use litboard_agent::{
    AgentRunEvent, AgentRuntime, AgentRuntimeConfig, AgentToolSet, AgentTurnOutcome, ApiDialect,
    ChatMessage, PermissionMode, ProviderConfig, RequestBudget, RetryPolicy, ToolRegistry,
};
use litboard_agent::plan::{register_plan_tools, restore_plan};
use litboard_net::{CancelToken, MockHttpClient, SseStream, SystemClock};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}};

const SAMPLE: &str = "synthetic_argument_marker";

/// 复现坏参数被当成空对象执行。
#[test]
fn malformed_json_never_reaches_read_handler() {
    let http = MockHttpClient::default();
    let (registry, reads, _) = probes();
    chat_calls(&http, &[("bad", "read_probe", Some("{"))], Some("tool_calls"));
    finish_chat(&http);
    let outcome = run_probe(&http, ApiDialect::Chat, &registry);
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    assert_rejected(&outcome, "bad");
}

/// 坏参数不能触发执行，同批合法空对象照常执行。
#[test]
fn rejects_invalid_arguments_without_running_tools() {
    let http = MockHttpClient::default();
    let (registry, reads, network) = probes();
    let bad = format!(r#"{{"query":"{SAMPLE}""#);
    chat_calls(&http, &[
        ("bad_read", "read_probe", Some(&bad)), ("bad_read_again", "read_probe", Some(&bad)),
        ("bad_network", "network_probe", None), ("bad_write", "write_probe", Some("null")),
        ("empty", "read_probe", Some("{}")),
    ], Some("length"));
    finish_chat(&http);
    let outcome = run(&http, ApiDialect::Chat, AgentToolSet::simple(&registry, &[]), false, &mut |event| {
        assert!(!matches!(event, AgentRunEvent::DomainCommandEmitted { .. } | AgentRunEvent::ApprovalRequired { .. }));
        if let AgentRunEvent::ToolCallStarted { args, .. } = event { assert!(!args.contains(SAMPLE)); }
    }, &mut |_, _, _, _| panic!("损坏参数发起了审批"));
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert_eq!(network.load(Ordering::Relaxed), 0);
    for id in ["bad_read", "bad_read_again", "bad_network", "bad_write"] { assert_rejected(&outcome, id); }
    assert_eq!(receipt(&outcome, "empty")["args"], json!({}));
    assert_eq!(http.recorded_requests().len(), 2);
    assert!(!outcome.partial);
    let wire = request(&http, 1);
    assert!(!wire.to_string().contains(SAMPLE));
    assert!(wire["messages"].as_array().unwrap().iter().any(|msg| {
        msg["tool_call_id"] == "bad_read" && msg["content"].as_str().unwrap().contains("完整参数")
    }));
}

/// 重发完整参数仍需审批并保留真实证据编号。
#[test]
fn resubmitted_arguments_require_approval_and_bind_plan_evidence() {
    let http = MockHttpClient::default();
    let (mut registry, reads, _) = probes();
    let (plan, transcript) = (Arc::new(Mutex::new(None)), Arc::new(Mutex::new(Vec::new())));
    register_plan_tools(&mut registry, plan.clone(), transcript.clone());
    chat_calls(&http, &[("bad", "write_probe", Some("{")), ("source", "read_probe", Some("{}"))], None);
    let proposal = json!({"goal":"核验","steps":[{"content":"核验结果","status":"completed","evidenceCallIds":["[c2]"]}]});
    chat_calls(&http, &[("corrected", "write_probe", Some(r#"{"id":"sample"}"#)),
        ("plan", "update_research_plan", Some(&proposal.to_string()))], Some("tool_calls"));
    finish_chat(&http);
    let tools = AgentToolSet { registry: &registry, definitions: &[], plan_slot: Some(plan), transcript_slot: Some(transcript), graph_slot: None };
    let (mut approvals, mut writes) = (0, 0);
    let outcome = run(&http, ApiDialect::Chat, tools, false, &mut |event| {
        if let AgentRunEvent::DomainCommandEmitted { id, approved, receipt, .. } = event {
            assert_eq!(id, "corrected");
            assert!(approved);
            writes += 1;
            receipt.complete(Ok(json!({"ok":true})));
        }
    }, &mut |id, tool, _, _| { assert_eq!((id, tool), ("corrected", "write_probe")); approvals += 1; Ok(true) });
    assert_rejected(&outcome, "bad");
    assert_eq!((reads.load(Ordering::Relaxed), approvals, writes), (1, 1, 1));
    let restored = restore_plan(&outcome.generated_messages).unwrap();
    assert_eq!(restored.steps[0].evidence_call_ids, ["source"]);
}

/// 历史重试仍拒绝完整的写入和联网请求。
#[test]
fn historical_retry_still_blocks_mutable_tools() {
    let http = MockHttpClient::default();
    let (registry, reads, network) = probes();
    chat_calls(&http, &[("bad", "write_probe", Some("{")), ("write", "write_probe", Some("{}")),
        ("network", "network_probe", Some("{}")), ("read", "read_probe", Some("{}"))], Some("tool_calls"));
    finish_chat(&http);
    let outcome = run(&http, ApiDialect::Chat, AgentToolSet::simple(&registry, &[]), true, &mut |event| {
        assert!(!matches!(event, AgentRunEvent::DomainCommandEmitted { .. }));
    }, &mut |_, _, _, _| panic!("历史重试发起了审批"));
    assert_rejected(&outcome, "bad");
    for id in ["write", "network"] {
        assert!(receipt(&outcome, id)["error"].as_str().unwrap().contains("仅执行只读操作"));
    }
    assert_eq!((reads.load(Ordering::Relaxed), network.load(Ordering::Relaxed)), (1, 0));
}

/// Responses 缺失结束参数不能变成合法空对象。
#[test]
fn responses_rejects_missing_done_arguments() {
    let http = MockHttpClient::default();
    let (registry, reads, _) = probes();
    push(&http, vec![
        json!({"type":"response.output_item.added","item":{"type":"function_call","id":"item1","call_id":"bad","name":"read_probe"}}),
        json!({"type":"response.function_call_arguments.delta","item_id":"item1","delta":format!("{{{SAMPLE}")}),
        json!({"type":"response.function_call_arguments.done","item_id":"item1"}),
        json!({"type":"response.output_item.added","item":{"type":"function_call","id":"item2","call_id":"empty","name":"read_probe"}}),
        json!({"type":"response.function_call_arguments.done","item_id":"item2","arguments":"{}"}),
        json!({"type":"response.incomplete"}),
    ], false);
    push(&http, vec![json!({"type":"response.output_text.delta","delta":"完成"}), json!({"type":"response.completed"})], false);
    let outcome = run_probe(&http, ApiDialect::Responses, &registry);
    assert_rejected(&outcome, "bad");
    assert_eq!(receipt(&outcome, "empty")["args"], json!({}));
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    let wire = request(&http, 1);
    assert!(wire["input"].as_array().unwrap().iter().any(|item| {
        item["type"] == "function_call_output" && item["call_id"] == "bad" && item["output"].as_str().unwrap().contains("完整参数")
    }));
}

/// Messages 保留已结束空对象并拒绝截断占位。
#[test]
fn messages_rejects_unfinished_blocks_and_partial_json() {
    let http = MockHttpClient::default();
    let (registry, reads, _) = probes();
    push(&http, vec![
        messages_call(0, "empty"), json!({"type":"content_block_stop","index":0}),
        messages_call(1, "bad"), json!({"type":"content_block_delta","index":1,
            "delta":{"type":"input_json_delta","partial_json":format!("{{{SAMPLE}")}}),
        messages_call(2, "missing"),
    ], false);
    push(&http, vec![json!({"type":"message_stop"})], false);
    let outcome = run_probe(&http, ApiDialect::Messages, &registry);
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert_eq!(receipt(&outcome, "empty")["args"], json!({}));
    assert_rejected(&outcome, "bad");
    assert_rejected(&outcome, "missing");
    let wire = request(&http, 1);
    assert!(!wire.to_string().contains(SAMPLE));
    assert_eq!(wire["messages"][1]["content"][0]["input"], json!({}));
    assert_ne!(wire["messages"][1]["content"][1]["input"], json!({}));
    assert_eq!(wire["messages"][2]["content"][1]["tool_use_id"], "bad");
}

/// 开始合成 Messages 工具块。
fn messages_call(index: usize, id: &str) -> Value {
    json!({"type":"content_block_start","index":index,"content_block":{"type":"tool_use","id":id,"name":"read_probe","input":{}}})
}

/// 运行预期无需审批的离线探针。
fn run_probe(http: &MockHttpClient, dialect: ApiDialect, registry: &ToolRegistry) -> AgentTurnOutcome {
    run(http, dialect, AgentToolSet::simple(registry, &[]), false, &mut |_| {}, &mut |_, _, _, _| panic!("合成探针发起了审批"))
}

/// 注册只读、联网和写入计数探针。
fn probes() -> (ToolRegistry, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let mut registry = ToolRegistry::default();
    let reads = Arc::new(AtomicUsize::new(0));
    let network = Arc::new(AtomicUsize::new(0));
    for (name, count, is_network) in [("read_probe", &reads, false), ("network_probe", &network, true)] {
        let count = Arc::clone(count);
        registry.register_read_tool(name, "合成探针", is_network, false, move |args, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(json!({"ok":true,"args":args}))
        });
    }
    registry.register_write_command("write_probe", "合成写入", "library:test", false);
    (registry, reads, network)
}

/// 推送 Chat 工具调用帧。
fn chat_calls(http: &MockHttpClient, calls: &[(&str, &str, Option<&str>)], stop: Option<&str>) {
    let calls: Vec<_> = calls.iter().enumerate().map(|(index, (id, name, args))| {
        let mut call = json!({"index":index,"id":id,"function":{"name":name}});
        if let Some(args) = args { call["function"]["arguments"] = json!(args); }
        call
    }).collect();
    push(http, vec![json!({"choices":[{"delta":{"tool_calls":calls},"finish_reason":stop}]})], stop.is_some());
}

/// 推送 Chat 末轮正文。
fn finish_chat(http: &MockHttpClient) {
    push(http, vec![json!({"choices":[{"delta":{"content":"完成"}}]})], true);
}

/// 使用内存桩发送流式帧。
fn push(http: &MockHttpClient, frames: Vec<Value>, closed: bool) {
    let mut lines: Vec<_> = frames.into_iter().map(|frame| format!("data: {frame}")).collect();
    if closed { lines.push("data: [DONE]".into()); }
    http.push_stream(Ok(SseStream { status: 200, headers: Default::default(), lines }));
}

/// 运行单轮离线助手。
fn run(
    http: &MockHttpClient, dialect: ApiDialect, tools: AgentToolSet<'_>, historical_retry: bool,
    events: &mut dyn FnMut(AgentRunEvent), approval: litboard_agent::runtime::ApprovalWaiter<'_>,
) -> AgentTurnOutcome {
    let cfg = AgentRuntimeConfig {
        session_id: "synthetic-session".into(), turn_id: "synthetic-turn".into(), model: "mock".into(),
        provider: ProviderConfig { base_url: "http://127.0.0.1".into(), api_key: String::new(),
            explicit_dialect: Some(dialect), user_agent: "isolated-test".into() },
        reasoning_effort: None, permission_mode: PermissionMode::Ask, budget: RequestBudget::default(),
        retry: RetryPolicy::default(), system_prompt: String::new(),
    };
    let input = ChatMessage { role: "user".into(), content: "验证工具参数".into(), ..Default::default() };
    let mut runtime = AgentRuntime::new(http.clone(), Arc::new(SystemClock));
    runtime.set_historical_retry(historical_retry);
    runtime.run_turn(&cfg, &[input], tools, &CancelToken::new(), events, approval).unwrap()
}

/// 按原调用编号读取结果。
fn receipt(outcome: &AgentTurnOutcome, id: &str) -> Value {
    let msg = outcome.generated_messages.iter().find(|msg| msg.tool_call_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("缺少工具回执 {id}"));
    serde_json::from_str(&msg.content).unwrap()
}

/// 核对回执明确拒绝且不包含原文。
fn assert_rejected(outcome: &AgentTurnOutcome, id: &str) {
    let value = receipt(outcome, id);
    assert_eq!(value["ok"], false);
    assert_eq!(value["denied"], false);
    assert!(value["error"].as_str().unwrap().contains("完整参数"));
    assert!(!value.to_string().contains(SAMPLE));
}

/// 读取实际发给离线模型的请求。
fn request(http: &MockHttpClient, index: usize) -> Value {
    serde_json::from_slice(http.recorded_requests()[index].body.as_deref().unwrap()).unwrap()
}
