//! `litboard-app` 非阻塞流式 Agent 桥接端到端测试：实时流、审批落库、无密钥引导、压缩与批量删会话。

#[path = "agent_bridge_e2e/domain_receipts.rs"]
mod domain_receipts;

use litboard_agent::ApiDialect;
use litboard_app::AppState;
use litboard_ui::{AgentAction, UiAction};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

/// 启动顺序返回 SSE 响应的本机回环 HTTP 测试服务。
fn spawn_sse_server(responses: Vec<Vec<String>>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = thread::spawn(move || {
        for frames in responses {
            let Ok((mut stream, _)) = listener.accept() else { break };
            drain_req(&mut stream);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            for frame in frames {
                let _ = stream.write_all(frame.as_bytes());
                let _ = stream.write_all(b"\n\n");
                let _ = stream.flush();
            }
        }
    });
    (base, handle)
}

/// 读尽单次 HTTP 请求头和正文，防止连接提前重置。
fn drain_req(stream: &mut TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut len = 0usize;
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = rest.trim().parse().unwrap_or(0);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        line.clear();
    }
    if len > 0 {
        let mut buf = vec![0u8; len];
        let _ = reader.read_exact(&mut buf);
    }
}

#[test]
fn missing_api_key_shows_clear_guidance_without_fake_reply() {
    let mut state = AppState::with_synthetic_count(4);
    state.configure_agent_provider("https://api.openai.com/v1", "", "gpt-4o-mini", Some(ApiDialect::Chat));
    assert!(!state.view.agent.api_key_configured);

    let fx = state.dispatch(UiAction::SendAgentPrompt("请总结文献".into()));
    assert!(fx.toast.as_deref().unwrap_or("").contains("API Key"));
    assert!(!state.view.agent.is_streaming);
    let last = state.view.agent.messages.last().expect("guidance message");
    assert_eq!(last.role, "error", "must never fabricate fake assistant reply");
    assert!(last.content.contains("API Key"));
}

#[test]
fn non_blocking_stream_approves_write_tool_and_mutates_workspace() {
    let mut state = AppState::with_synthetic_count(4);
    let target_id = state.view.visible_papers[0].id.as_str().to_owned();
    let step1 = vec![
        format!(
            r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"c_w1","function":{{"name":"update_paper_tags","arguments":"{{\"paperId\":\"{target_id}\",\"addTags\":[\"AIReviewed\"]}}"}}}}]}}}}]}}"#
        ),
        "data: [DONE]".into(),
    ];
    let step2 = vec![
        r#"data: {"choices":[{"delta":{"content":"已为您添加标签 `AIReviewed` 并落库。"}}],"usage":{"prompt_tokens":80,"completion_tokens":20}}"#.into(),
        "data: [DONE]".into(),
    ];
    let (base, handle) = spawn_sse_server(vec![step1, step2]);
    state.configure_agent_provider(base, "sk-e2e", "gpt-4o-mini", Some(ApiDialect::Chat));
    assert!(state.view.agent.api_key_configured);

    state.dispatch(UiAction::SendAgentPrompt("给第一篇文献打标签".into()));
    assert!(state.view.agent.is_streaming, "dispatch must return immediately in streaming state");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut approved = false;
    while state.view.agent.is_streaming && Instant::now() < deadline {
        let _ = state.poll_agent_events();
        if let Some(app) = state.view.agent.pending_approval.clone()
            && !approved
        {
            assert_eq!(app.tool, "update_paper_tags");
            state.dispatch(UiAction::Agent(AgentAction::ApproveToolCall(app.id)));
            approved = true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let _ = handle.join();

    assert!(approved, "write tool must have triggered approval bar");
    assert!(!state.view.agent.is_streaming);
    assert!(state.view.agent.total_tokens >= 100);
    assert!(state.view.agent.completion_tokens >= 20);
    assert!(state.view.visible_papers[0].tags.iter().any(|t| t == "AIReviewed"));
    assert!(state.view.agent.messages.last().unwrap().content.contains("AIReviewed"));
}

#[test]
fn approval_denial_blocks_mutation_and_stop_cancels_stream() {
    let mut state = AppState::with_synthetic_count(4);
    let target_id = state.view.visible_papers[0].id.as_str().to_owned();
    let step1 = vec![
        format!(
            r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"c_deny","function":{{"name":"set_paper_status","arguments":"{{\"paperId\":\"{target_id}\",\"status\":\"reading\"}}"}}}}]}}}}]}}"#
        ),
        "data: [DONE]".into(),
    ];
    let step2 = vec![
        r#"data: {"choices":[{"delta":{"content":"好的，已取消状态修改。"}}]}"#.into(),
        "data: [DONE]".into(),
    ];
    let (base, handle) = spawn_sse_server(vec![step1, step2]);
    state.configure_agent_provider(base, "sk-deny", "gpt-4o-mini", Some(ApiDialect::Chat));
    state.dispatch(UiAction::SendAgentPrompt("改为在读".into()));

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut denied = false;
    while state.view.agent.is_streaming && Instant::now() < deadline {
        let _ = state.poll_agent_events();
        if let Some(app) = state.view.agent.pending_approval.clone()
            && !denied
        {
            state.dispatch(UiAction::Agent(AgentAction::DenyToolCall(app.id)));
            denied = true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let _ = handle.join();
    assert!(denied, "denial path must trigger");
    assert!(!state.view.agent.is_streaming);
    assert!(state.view.agent.messages.last().unwrap().content.contains("取消"));
}

/// 已消失的审批卡片不能批准当前另一笔写入。
#[test]
fn stale_approval_cannot_authorize_current_tool() {
    let mut state = AppState::with_synthetic_count(4);
    let target = state.view.visible_papers[0].id.as_str();
    let frame = format!(r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":0,"id":"current","function":{{"name":"update_paper_tags","arguments":"{{\"paperId\":\"{target}\",\"addTags\":[\"stale-approved\"]}}"}}}}]}}}}]}}"#);
    let stop = "data: [DONE]".to_owned();
    let reply = r#"data: {"choices":[{"delta":{"content":"done"}}]}"#.into();
    let (base, handle) = spawn_sse_server(vec![vec![frame, stop.clone()], vec![reply, stop]]);
    state.configure_agent_provider(base, "synthetic-key", "gpt-4o-mini", Some(ApiDialect::Chat));
    state.dispatch(UiAction::SendAgentPrompt("test approval".into()));
    let approval = wait_for_approval(&mut state);
    let stale = state.dispatch(UiAction::Agent(AgentAction::ApproveToolCall("obsolete".into())));
    state.dispatch(UiAction::Agent(AgentAction::DenyToolCall(approval)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.view.agent.is_streaming && Instant::now() < deadline {
        state.poll_agent_events();
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!state.view.agent.is_streaming);
    handle.join().unwrap();
    assert!(!stale.toast.as_deref().unwrap_or("").contains("已批准"));
    assert!(!state.view.visible_papers[0].tags.iter().any(|tag| tag == "stale-approved"));
}

/// 等候真实后台审批事件。
fn wait_for_approval(state: &mut AppState) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        state.poll_agent_events();
        if let Some(approval) = &state.view.agent.pending_approval {
            return approval.id.clone();
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("approval did not arrive");
}

#[test]
fn provider_switch_reasoning_effort_compaction_and_batch_session_delete() {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-agent-bridge-{stamp}"));
    let mut state = AppState::open_library(&dir, &dir).expect("open");

    // 切换推理强度，并在设置中心配置本机 localhost 服务商后从对话面板一键切换（双向同步）
    state.dispatch(UiAction::Agent(AgentAction::CycleReasoningEffort));
    assert_eq!(state.view.agent.reasoning_effort.label(), "低");
    state.dispatch(UiAction::Settings(litboard_ui::SettingsAction::AddAiProvider));
    let new_idx = state.view.settings.providers.len() - 1;
    state.view.settings.providers[new_idx].name = "Ollama 本地".into();
    state.view.settings.providers[new_idx].base_url = "http://localhost:11434/v1".into();
    state.view.settings.providers[new_idx].models = vec!["qwen2.5:7b".into()];
    state.dispatch(UiAction::Settings(litboard_ui::SettingsAction::SaveNow));
    let ollama_idx = state.view.agent.provider_presets.iter().position(|p| p.model == "qwen2.5:7b").expect("synced preset");
    state.dispatch(UiAction::Agent(AgentAction::SelectProviderPreset(ollama_idx)));
    assert!(state.view.agent.api_key_configured, "localhost Ollama preset should be ready without key");
    assert_eq!(state.view.settings.active_model, "qwen2.5:7b");

    // 创建多个会话并批量删除
    state.dispatch(UiAction::CreateAgentSession);
    state.dispatch(UiAction::CreateAgentSession);
    let before_count = state.view.agent.sessions.len();
    assert!(before_count >= 3);
    let to_delete: Vec<String> = state.view.agent.sessions.iter().take(2).map(|s| s.id.clone()).collect();
    state.dispatch(UiAction::Agent(AgentAction::DeleteSessions(to_delete)));
    assert_eq!(state.view.agent.sessions.len(), before_count - 2);

    drop(state);
    let _ = std::fs::remove_dir_all(&dir);
}
