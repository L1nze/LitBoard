//! 端到端测试：真实 `LiveHttpClient` + `127.0.0.1` SSE 模拟服务 + `AgentRuntime` + 本地工具 + 审批 + 压缩。

use litboard_agent::{
    AgentRunEvent, AgentRuntime, AgentRuntimeConfig, AgentToolSet, ApiDialect, ChatMessage,
    PermissionMode, ProviderConfig, RequestBudget, RetryPolicy, SessionStore,
    build_local_tool_registry, compact_session_with_archive, local_tool_definitions,
};
use litboard_net::{CancelToken, LiveHttpClient, SystemClock};
use litboard_protocol::{FolderSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_search::{FulltextEntry, FulltextStore, SharedFulltextStore};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

static E2E_SEQ: AtomicU64 = AtomicU64::new(1);

/// 启动按请求序依次返回预设 SSE 帧列表的本机 HTTP 服务。
fn spawn_sse_sequence(responses: Vec<Vec<String>>, delay_ms: u64) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = thread::spawn(move || {
        for frames in responses {
            let Ok((mut stream, _)) = listener.accept() else { break };
            drain_http_request(&mut stream);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            for frame in frames {
                let _ = stream.write_all(frame.as_bytes());
                let _ = stream.write_all(b"\n\n");
                let _ = stream.flush();
                if delay_ms > 0 {
                    thread::sleep(Duration::from_millis(delay_ms));
                }
            }
        }
    });
    (base, handle)
}

/// 读尽单个 HTTP 请求头（及按 Content-Length 读完请求体），避免对端 reset。
fn drain_http_request(stream: &mut TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut content_len = 0usize;
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:") {
            content_len = rest.trim().parse().unwrap_or(0);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        line.clear();
    }
    if content_len > 0 {
        let mut body = vec![0u8; content_len];
        let _ = std::io::Read::read_exact(&mut reader, &mut body);
    }
}

/// 构造含 1 篇测试文献、目录与长全文页的本地工作区与 `SharedFulltextStore`。
fn sample_workspace_and_fulltext() -> (Arc<WorkspaceSnapshot>, Arc<SharedFulltextStore>) {
    let mut paper: PaperSnapshot = serde_json::from_str(r#"{"id":"p_demo_1"}"#).expect("paper");
    paper.title = "Rust Native Academic Workbench".into();
    paper.authors = vec!["Lin, Ada".into()];
    paper.year = Some(2025);
    paper.venue = "SOSP".into();
    paper.status = "unread".into();
    paper.tags = vec!["Rust".into(), "AI".into()];
    paper.folder_ids = vec!["f_sys".into()];
    paper.abstract_text = "Pure Rust desktop workbench with local SQLite and streaming LLM runtime.".into();
    let ws = Arc::new(WorkspaceSnapshot {
        papers: vec![paper],
        notes: Vec::new(),
        folders: vec![FolderSnapshot {
            id: "f_sys".into(), name: "系统架构".into(), parent_id: String::new(),
            sort_index: 0, updated_at: 1, deleted_at: None,
        }],
        saved_searches: Vec::new(),
        tag_colors: Default::default(),
        tag_color_records: Vec::new(),
    });
    let ft = FulltextStore::open_in_memory().expect("ft");
    let long_page = format!("{}{}", "A".repeat(220), "TARGET_CONTINUATION_SEGMENT");
    ft.put(&FulltextEntry {
        paper_id: "p_demo_1".into(), attachment_id: "att_p_demo_1".into(),
        fingerprint: "fp1".into(), method: "mupdf".into(), pages: vec![long_page], updated_at: 1,
    }).expect("put ft");
    (ws, Arc::new(SharedFulltextStore::new(ft)))
}

/// 构造指向本机模拟服务器的 `AgentRuntimeConfig`。
fn runtime_cfg(base_url: String, dialect: ApiDialect, mode: PermissionMode) -> AgentRuntimeConfig {
    AgentRuntimeConfig {
        session_id: "s_e2e".into(),
        turn_id: format!("t_{}", E2E_SEQ.fetch_add(1, Ordering::Relaxed)),
        provider: ProviderConfig {
            base_url, api_key: "sk-local-test".into(),
            explicit_dialect: Some(dialect), user_agent: "LitBoard-Test".into(),
        },
        model: "test-model".into(),
        reasoning_effort: Some("medium".into()),
        permission_mode: mode,
        budget: RequestBudget::default(),
        retry: RetryPolicy::default(),
        system_prompt: "You are a concise research assistant.".into(),
    }
}

#[test]
fn three_protocols_stream_live_over_loopback_sse() {
    let chat_frames = vec![
        r#"data: {"choices":[{"delta":{"reasoning_content":"step1 "}}]}"#.into(),
        r#"data: {"choices":[{"delta":{"content":"Chat OK"}}],"usage":{"prompt_tokens":10,"completion_tokens":5}}"#.into(),
        "data: [DONE]".into(),
    ];
    let resp_frames = vec![
        r#"data: {"type":"response.reasoning_text.delta","delta":"think "}"#.into(),
        r#"data: {"type":"response.output_text.delta","delta":"Responses OK"}"#.into(),
        r#"data: {"type":"response.completed","response":{"usage":{"input_tokens":12,"output_tokens":6}}}"#.into(),
    ];
    let anth_frames = vec![
        r#"data: {"type":"message_start","message":{"usage":{"input_tokens":15,"output_tokens":0}}}"#.into(),
        r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"plan "}}"#.into(),
        r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Anthropic OK"}}"#.into(),
        r#"data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":7}}"#.into(),
        r#"data: {"type":"message_stop"}"#.into(),
    ];
    let (base, handle) = spawn_sse_sequence(vec![chat_frames, resp_frames, anth_frames], 0);
    let (ws, ft) = sample_workspace_and_fulltext();
    let reg = build_local_tool_registry(ws, Some(ft));
    let defs = local_tool_definitions();
    let history = vec![ChatMessage { role: "user".into(), content: "ping".into(), ..Default::default() }];
    let mut rt = AgentRuntime::new(LiveHttpClient::for_llm(), Arc::new(SystemClock));
    let cancel = CancelToken::new();

    for (dialect, expected_text) in [
        (ApiDialect::Chat, "Chat OK"),
        (ApiDialect::Responses, "Responses OK"),
        (ApiDialect::Messages, "Anthropic OK"),
    ] {
        let mut events = Vec::new();
        let out = rt.run_turn(
            &runtime_cfg(base.clone(), dialect, PermissionMode::Auto),
            &history, AgentToolSet::simple(&reg, &defs), &cancel,
            &mut |e| events.push(e),
            &mut |_, _, _, _| Ok(false),
        ).expect("protocol run ok");
        assert_eq!(out.generated_messages.last().unwrap().content, expected_text);
        assert!(events.iter().any(|e| matches!(e, AgentRunEvent::ReasoningDelta(_))));
        assert!(events.iter().any(|e| matches!(e, AgentRunEvent::UsageUpdate { total_tokens, .. } if *total_tokens > 0)));
        assert!(events.contains(&AgentRunEvent::Finished));
    }
    let _ = handle.join();
}

/// 构造读取工具、写入工具和最终回复的 SSE 夹具。
fn multi_turn_responses() -> Vec<Vec<String>> {
    let step1_read_tools = vec![
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c_read","function":{"name":"read_paper_fulltext","arguments":"{\"paperId\":\"p_demo_1\",\"fromPage\":1,\"fromChar\":210,\"capChars\":200}"}}]}}]}"#.into(),
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":1,"id":"c_meta","function":{"name":"list_folders_and_tags","arguments":"{}"}}]}}]}"#.into(),
        "data: [DONE]".into(),
    ];
    let step2_write_tool = vec![
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c_tag","function":{"name":"update_paper_tags","arguments":"{\"paperId\":\"p_demo_1\",\"addTags\":[\"Verified\"]}"}}]}}]}"#.into(),
        "data: [DONE]".into(),
    ];
    let step3_final = vec![
        r#"data: {"choices":[{"delta":{"content":"已读取续读片段并更新标签。"}}]}"#.into(),
        "data: [DONE]".into(),
    ];
    vec![step1_read_tools, step2_write_tool, step3_final]
}

/// 校验续读结果、写入审批、领域命令回执与最终回复。
fn assert_multi_turn_results(messages: &[ChatMessage], events: &[AgentRunEvent], approval_prompts: usize) {
    assert_eq!(approval_prompts, 1, "write tool must pause for user approval in Auto mode");
    let tool_msg = messages.iter().find(|m| m.name.as_deref() == Some("read_paper_fulltext")).unwrap();
    assert!(tool_msg.content.contains("TARGET_CONTINUATION_SEGMENT"), "fromChar continuation must work");
    assert!(events.iter().any(|e| matches!(e, AgentRunEvent::ApprovalRequired { tool, .. } if tool == "update_paper_tags")));
    assert!(events.iter().any(|e| matches!(e, AgentRunEvent::DomainCommandEmitted { command, .. } if command.channel == "library:update-paper-tags")));
    let write = messages.iter().find(|m| m.name.as_deref() == Some("update_paper_tags")).unwrap();
    let receipt: serde_json::Value = serde_json::from_str(&write.content).unwrap();
    assert_eq!(receipt["ok"], true);
    assert_eq!(receipt["paperId"], "p_demo_1");
    assert_eq!(messages.last().unwrap().content, "已读取续读片段并更新标签。");
}

/// 验证多轮本地工具读取及审批后的写入命令。
#[test]
fn multi_turn_local_read_tools_and_approval_gated_write_command() {
    let (base, handle) = spawn_sse_sequence(multi_turn_responses(), 0);
    let (ws, ft) = sample_workspace_and_fulltext();
    let reg = build_local_tool_registry(ws, Some(ft));
    let defs = local_tool_definitions();
    let history = vec![ChatMessage { role: "user".into(), content: "读全文并打标签".into(), ..Default::default() }];
    let mut rt = AgentRuntime::new(LiveHttpClient::for_llm(), Arc::new(SystemClock));
    let mut events = Vec::new();
    let mut approval_prompts = 0usize;

    let out = rt.run_turn(
        &runtime_cfg(base, ApiDialect::Chat, PermissionMode::Auto),
        &history, AgentToolSet::simple(&reg, &defs), &CancelToken::new(),
        &mut |e| {
            if let AgentRunEvent::DomainCommandEmitted { receipt, .. } = &e {
                receipt.complete(Ok(serde_json::json!({"ok":true,"paperId":"p_demo_1","summary":"测试宿主已提交"})));
            }
            events.push(e);
        },
        &mut |_, tool, _, _| {
            approval_prompts += 1;
            assert_eq!(tool, "update_paper_tags");
            Ok(true)
        },
    ).expect("multi-turn run ok");

    assert_multi_turn_results(&out.generated_messages, &events, approval_prompts);
    let _ = handle.join();
}

#[test]
fn eof_truncation_cancel_and_context_compaction_preserve_archive() {
    // 1. 缺失 [DONE] 的异常 EOF 截断检测
    let truncated_frames = vec![r#"data: {"choices":[{"delta":{"content":"Partial answer"}}]}"#.into()];
    let (base_eof, h_eof) = spawn_sse_sequence(vec![truncated_frames], 0);
    let (ws, ft) = sample_workspace_and_fulltext();
    let reg = build_local_tool_registry(ws, Some(ft));
    let defs = local_tool_definitions();
    let history = vec![ChatMessage { role: "user".into(), content: "hi".into(), ..Default::default() }];
    let mut rt = AgentRuntime::new(LiveHttpClient::for_llm(), Arc::new(SystemClock));
    let mut eof_events = Vec::new();
    let eof_out = rt.run_turn(
        &runtime_cfg(base_eof, ApiDialect::Chat, PermissionMode::Auto),
        &history, AgentToolSet::simple(&reg, &defs), &CancelToken::new(),
        &mut |e| eof_events.push(e),
        &mut |_, _, _, _| Ok(false),
    ).expect("eof returns partial outcome");
    assert!(eof_out.partial);
    assert_eq!(eof_out.generated_messages[0].content, "Partial answer");
    assert!(eof_events.iter().any(|e| matches!(e, AgentRunEvent::Failed(_))));
    let _ = h_eof.join();

    // 2. 生成中途 CancelToken 立即中断
    let slow_frames = vec![
        r#"data: {"choices":[{"delta":{"content":"Chunk1 "}}]}"#.into(),
        r#"data: {"choices":[{"delta":{"content":"Chunk2"}}]}"#.into(),
        "data: [DONE]".into(),
    ];
    let (base_cancel, h_cancel) = spawn_sse_sequence(vec![slow_frames], 150);
    let cancel = CancelToken::new();
    let cancel_trigger = cancel.clone();
    let mut cancel_events = Vec::new();
    let cancel_out = rt.run_turn(
        &runtime_cfg(base_cancel, ApiDialect::Chat, PermissionMode::Auto),
        &history, AgentToolSet::simple(&reg, &defs), &cancel,
        &mut |e| {
            if matches!(e, AgentRunEvent::TextDelta(_)) {
                cancel_trigger.cancel();
            }
            cancel_events.push(e);
        },
        &mut |_, _, _, _| Ok(false),
    ).expect("cancelled cleanly");
    assert!(cancel_out.aborted);
    assert!(cancel_events.contains(&AgentRunEvent::Cancelled));
    let _ = h_cancel.join();

    // 3. 上下文压缩：统计压缩前后估算 token 并保留历史存档
    let root = std::env::temp_dir().join(format!("litboard-compact-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let store = SessionStore::at_workspace_root(&root);
    let (entry, mut doc) = store.create("长对话压缩测试", "gpt-4o").expect("create");
    for i in 0..8 {
        doc.messages.push(ChatMessage {
            role: if i % 2 == 0 { "user" } else { "assistant" }.into(),
            content: format!("第 {i} 轮讨论内容：{}", "学术方法对比与实验误差分析说明。".repeat(8)),
            ..Default::default()
        });
    }
    store.commit(&entry.id, doc).expect("commit");
    let (archive, res) = compact_session_with_archive(&store, &entry.id, 4).expect("compact").expect("some");
    assert_eq!(res.summarized_count, 4);
    assert!(res.after_tokens < res.before_tokens);
    let archived_doc = store.read(&archive.id).expect("read archive");
    assert_eq!(archived_doc.messages.len(), 8, "original transcript must stay intact in archive");
    let active_doc = store.read(&entry.id).expect("read compacted");
    assert_eq!(active_doc.messages.len(), 5);
    assert_eq!(store.delete_many(&[archive.id]).expect("delete archive"), 1);
    let _ = std::fs::remove_dir_all(&root);
    let _ = json!({});
}
