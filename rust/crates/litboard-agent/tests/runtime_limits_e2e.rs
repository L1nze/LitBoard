//! 模型请求的上下文、降额重试和流截断回归。

use litboard_agent::{AgentRuntime, AgentRuntimeConfig, AgentToolSet, ApiDialect, ChatMessage, PermissionMode, ProviderConfig, RequestBudget, RetryPolicy, ToolRegistry};
use litboard_net::{CancelToken, MockHttpClient, NetError, SseStream, SystemClock};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

/// 构造无外网的合成运行配置。
fn config() -> AgentRuntimeConfig {
    AgentRuntimeConfig {
        session_id: "synthetic-session".into(), turn_id: "synthetic-turn".into(), model: "mock".into(),
        provider: ProviderConfig { base_url: "http://127.0.0.1".into(), api_key: "test".into(),
            explicit_dialect: Some(ApiDialect::Chat), user_agent: "litboard-test".into() },
        reasoning_effort: None, permission_mode: PermissionMode::Auto,
        budget: RequestBudget::from_limits(30_000, 2048), retry: RetryPolicy::default(),
        system_prompt: "test rules".into(),
    }
}

/// 构造指定角色的测试消息。
fn message(role: &str, content: String) -> ChatMessage {
    ChatMessage { role: role.into(), content, ..Default::default() }
}

/// 加入成功或截断的 SSE 响应。
fn push_sse(http: &MockHttpClient, lines: &[&str]) {
    http.push_stream(Ok(SseStream {
        status: 200, headers: HashMap::new(), lines: lines.iter().map(|line| (*line).into()).collect(),
    }));
}

/// 按上游返回拒绝信息。
fn push_rejection(http: &MockHttpClient, error: &str) {
    http.push_stream(Err(NetError::HttpStatus { status: 400, retry_after_secs: None, body_snippet: error.into() }));
}

/// 运行一轮并返回实际编码的请求记录。
fn run(http: &MockHttpClient, cfg: &AgentRuntimeConfig, history: &[ChatMessage]) -> (litboard_agent::AgentTurnOutcome, Vec<Value>) {
    let mut runtime = AgentRuntime::new(http.clone(), Arc::new(SystemClock));
    let registry = ToolRegistry::default();
    let outcome = runtime.run_turn(cfg, history, AgentToolSet::simple(&registry, &[]), &CancelToken::new(),
        &mut |_| {}, &mut |_, _, _, _| panic!("unexpected approval")).unwrap();
    (outcome, http.recorded_requests().iter().map(|wire| serde_json::from_slice(wire.body.as_deref().unwrap()).unwrap()).collect())
}

/// 上下文溢出与输出拒绝分别降额一次。
#[test]
fn explicit_provider_limits_retry_with_smaller_requests() {
    let http = MockHttpClient::default();
    push_rejection(&http, "max_tokens is too large; must be less than or equal to 1024");
    push_rejection(&http, "context_length_exceeded");
    push_sse(&http, &[r#"data: {"choices":[{"delta":{"content":"ok"}}]}"#, "data: [DONE]"]);
    let history = vec![message("user", "old".into()), message("assistant", "evidence ".repeat(8000)),
        message("user", "original latest question".into())];
    let (outcome, requests) = run(&http, &config(), &history);
    assert_eq!(outcome.generated_messages[0].content, "ok");
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0]["max_tokens"], 2048);
    assert_eq!(requests[1]["max_tokens"], 1024);
    assert_eq!(requests[2]["max_tokens"], 1024);
    assert_eq!(requests[1]["messages"][1]["content"], "old");
    assert_eq!(requests[2]["messages"].as_array().unwrap().len(), 2);
    assert_eq!(requests[2]["messages"][1]["content"], "original latest question");
}

/// 输出截断与已流出的错误保留部分正文。
#[test]
fn stream_with_partial_content_is_never_replayed() {
    for tail in [r#"data: {"choices":[{"finish_reason":"length"}]}"#,
        r#"data: {"error":{"message":"max_tokens maximum is 1024"}}"#]
    {
        let http = MockHttpClient::default();
        push_sse(&http, &[r#"data: {"choices":[{"delta":{"content":"partial"}}]}"#, tail, "data: [DONE]"]);
        let (outcome, requests) = run(&http, &config(), &[message("user", "question".into())]);
        assert!(outcome.partial);
        assert_eq!(outcome.generated_messages[0].content, "partial");
        assert_eq!(requests.len(), 1);
    }
}
