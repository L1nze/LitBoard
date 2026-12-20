//! 生成中排队（Steering Queue）接续与历史会话行内重命名/完整分支端到端测试。

use cpui::{Context, Offscreen};
use litboard_agent::ApiDialect;
use litboard_app::LitBoardApp;
use litboard_ui::{AgentAction, RightPanelTab, ThemePreset, UiAction, install_translations, theme_for_preset};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// 读尽单次 HTTP 请求并提取正文。
fn read_req_body(stream: &mut TcpStream) -> String {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let (mut len, mut line) = (0usize, String::new());
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = rest.trim().parse().unwrap_or(0);
        }
        if line == "\r\n" || line == "\n" { break; }
        line.clear();
    }
    if len == 0 { return String::new(); }
    let mut buf = vec![0u8; len];
    let _ = reader.read_exact(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// 启动带第一轮放行门闩的回环 SSE 测试服务，以便精准测试生成中排队。
fn spawn_gated_sse_server(
    responses: Vec<Vec<String>>,
    gate: Arc<(Mutex<bool>, Condvar)>,
) -> (String, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let bodies_ref = Arc::clone(&bodies);
    let handle = thread::spawn(move || {
        for (idx, frames) in responses.into_iter().enumerate() {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let req_body = read_req_body(&mut stream);
            bodies_ref.lock().unwrap().push(req_body);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            for (fi, frame) in frames.iter().enumerate() {
                if idx == 0 && fi == 1 {
                    let (lock, cvar) = &*gate;
                    let mut ready = lock.lock().unwrap();
                    while !*ready { ready = cvar.wait(ready).unwrap(); }
                }
                let _ = stream.write_all(frame.as_bytes());
                let _ = stream.write_all(b"\n\n");
                let _ = stream.flush();
            }
        }
    });
    (base, bodies, handle)
}

/// 导出离屏渲染 PNG（仅当环境变量 `LITBOARD_RESEARCH_SHOT_DIR` 存在时写盘）。
fn maybe_export_shot(app: &mut LitBoardApp, file_name: &str) {
    let Ok(dir) = std::env::var("LITBOARD_RESEARCH_SHOT_DIR") else { return };
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(theme_for_preset(ThemePreset::AcademicSlate));
    ctx.frame(&mut target, app);
    ctx.frame(&mut target, app);
    let snap = target.snapshot();
    let _ = fs::create_dir_all(&dir);
    let file = File::create(Path::new(&dir).join(file_name)).expect("png");
    let mut enc = png::Encoder::new(BufWriter::new(file), snap.width, snap.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("header");
    let mut rgba = Vec::with_capacity(snap.pixels.len() * 4);
    for &p in &snap.pixels {
        rgba.extend_from_slice(&[((p >> 16) & 0xff) as u8, ((p >> 8) & 0xff) as u8, (p & 0xff) as u8, ((p >> 24) & 0xff) as u8]);
    }
    writer.write_image_data(&rgba).expect("write");
}

#[test]
fn steering_queue_drains_automatically_after_streaming_turn_finishes() {
    install_translations();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let turn1 = vec![
        r#"data: {"choices":[{"delta":{"content":"第一轮正在分析…"}}]}"#.into(),
        r#"data: {"choices":[{"delta":{"content":"已完成第一轮。"}}],"usage":{"prompt_tokens":30,"completion_tokens":12}}"#.into(),
        "data: [DONE]".into(),
    ];
    let turn2 = vec![
        r#"data: {"choices":[{"delta":{"content":"收到排队补充要求，已追加对比表。"}}],"usage":{"prompt_tokens":50,"completion_tokens":16}}"#.into(),
        "data: [DONE]".into(),
    ];
    let (base, bodies, handle) = spawn_gated_sse_server(vec![turn1, turn2], Arc::clone(&gate));
    let mut app = LitBoardApp::with_synthetic_count(8);
    app.state.configure_agent_provider(base, "sk-steer", "gpt-4o-mini", Some(ApiDialect::Chat));
    app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AiAssistant));

    app.state.dispatch(UiAction::SendAgentPrompt("第一轮分析当前库".into()));
    assert!(app.state.view.agent.is_streaming);

    // 生成中追加两项排队要求并移除第二项，验证不中断当前流
    app.state.dispatch(UiAction::Agent(AgentAction::EnqueueSteering("补充：请输出方法对比表".into())));
    app.state.dispatch(UiAction::Agent(AgentAction::EnqueueSteering("临时取消项".into())));
    app.state.dispatch(UiAction::Agent(AgentAction::RemoveSteering(1)));
    assert_eq!(app.state.view.agent.pending_steering, vec!["补充：请输出方法对比表".to_string()]);
    assert!(app.state.view.agent.is_streaming);

    // 导出生成中排队胶囊截图供目检
    maybe_export_shot(&mut app, "ai_panel_steering_queue.png");

    // 放行第一轮，等待第一轮结束并自动接续第二轮排队要求
    {
        let (lock, cvar) = &*gate;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }
    let deadline = Instant::now() + Duration::from_secs(6);
    while (app.state.view.agent.is_streaming || !app.state.view.agent.pending_steering.is_empty()) && Instant::now() < deadline {
        let _ = app.state.poll_agent_events();
        thread::sleep(Duration::from_millis(15));
    }
    let _ = handle.join();

    assert!(app.state.view.agent.pending_steering.is_empty());
    let reqs = bodies.lock().unwrap();
    assert_eq!(reqs.len(), 2, "turn 2 should auto-trigger from steering queue");
    assert!(reqs[1].contains("补充：请输出方法对比表"));
    assert!(app.state.view.agent.messages.iter().any(|m| m.content.contains("已追加对比表")));
}

#[test]
fn history_session_rename_and_full_fork_preserve_tool_pairing() {
    install_translations();
    let gate = Arc::new((Mutex::new(true), Condvar::new()));
    let step1 = vec![
        r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c_rf1","function":{"name":"list_folders_and_tags","arguments":"{}"}}]}}]}"#.into(),
        "data: [DONE]".into(),
    ];
    let step2 = vec![
        r#"data: {"choices":[{"delta":{"content":"已盘点目录与标签。"}}]}"#.into(),
        "data: [DONE]".into(),
    ];
    let (base, _, handle) = spawn_gated_sse_server(vec![step1, step2], gate);
    let mut app = LitBoardApp::with_synthetic_count(6);
    app.state.configure_agent_provider(base, "sk-rf", "gpt-4o-mini", Some(ApiDialect::Chat));
    app.state.dispatch(UiAction::SetRightPanel(RightPanelTab::AiAssistant));
    app.state.dispatch(UiAction::SendAgentPrompt("盘点一下我的文件夹与标签".into()));

    let deadline = Instant::now() + Duration::from_secs(5);
    while app.state.view.agent.is_streaming && Instant::now() < deadline {
        let _ = app.state.poll_agent_events();
        thread::sleep(Duration::from_millis(15));
    }
    let _ = handle.join();

    let sid = app.state.view.agent.active_session_id.clone().expect("active session");
    let fx_rename = app.state.dispatch(UiAction::Agent(AgentAction::RenameSession {
        session_id: sid.clone(),
        new_title: "精读综述主线".into(),
    }));
    assert!(fx_rename.toast.as_deref().unwrap_or("").contains("精读综述主线"));
    assert!(app.state.view.agent.sessions.iter().any(|s| s.id == sid && s.title == "精读综述主线"));

    let before_count = app.state.view.agent.sessions.len();
    let fx_fork = app.state.dispatch(UiAction::Agent(AgentAction::ForkSession(sid.clone())));
    assert!(fx_fork.toast.as_deref().unwrap_or("").contains("分支"));
    assert_eq!(app.state.view.agent.sessions.len(), before_count + 1);
    let forked_id = app.state.view.agent.active_session_id.clone().expect("forked active");
    assert_ne!(forked_id, sid);
    assert!(app.state.view.agent.messages.iter().any(|m| !m.tool_calls.is_empty()), "fork must preserve tool calls");

    app.state.view.agent.history_open = true;
    maybe_export_shot(&mut app, "ai_panel_history_rename_fork.png");
}
