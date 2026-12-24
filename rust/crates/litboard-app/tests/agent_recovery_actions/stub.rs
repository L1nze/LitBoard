//! 离线回环模型及会话操作测试桩。

use litboard_agent::{ApiDialect, ChatMessage};
use litboard_app::{AppState, LitBoardApp};
use litboard_ui::ai_state::AgentMessageKey;
use litboard_ui::{SettingsAction, UiAction};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// 创建不含点目录前缀的隔离工作区。
pub(super) fn workspace() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("litboard-ai-replay-").tempdir().unwrap()
}

/// 只记录发往回环模型的请求正文。
fn request_body(stream: &TcpStream) -> Value {
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut size = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") { size = n.trim().parse().unwrap(); }
    }
    assert!(size > 0 && size < 4_000_000);
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// 响应预设 SSE 序列并记录请求正文。
pub(super) fn loopback(responses: Vec<Vec<Value>>) -> (String, JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let worker = thread::spawn(move || responses.into_iter().map(|lines| serve(&listener, lines)).collect());
    (base, worker)
}

/// 为单个回环请求返回合成数据。
fn serve(listener: &TcpListener, lines: Vec<Value>) -> Value {
    let mut stream = wait_for(|| listener.accept().ok().map(|(stream, _)| stream));
    stream.set_nonblocking(false).unwrap();
    let body = request_body(&stream);
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").unwrap();
    for line in lines { write!(stream, "data: {line}\n\n").unwrap(); }
    write!(stream, "data: [DONE]\n\n").unwrap();
    body
}

/// 等待有界的异步测试状态。
pub(super) fn wait_for<T>(mut read: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(12);
    loop {
        if let Some(result) = read() { return result; }
        assert!(Instant::now() < until, "synthetic operation timed out");
        thread::sleep(Duration::from_millis(8));
    }
}

/// 刷新实际桌面事件直至本轮落盘。
pub(super) fn finish(state: &mut AppState) {
    wait_for(|| { state.poll_agent_events(); (!state.view.agent.is_streaming).then_some(()) });
}

/// 保存测试设置并连接回环模型。
pub(super) fn configure(state: &mut AppState, base: String, permission: &str) {
    state.view.settings.permission_mode = permission.into();
    state.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    state.configure_agent_provider(base, "synthetic-only", "mock", Some(ApiDialect::Chat));
}

/// 创建消息气泡动作的真实下标。
pub(super) fn key(state: &AppState, bubble: usize) -> AgentMessageKey {
    AgentMessageKey {
        session_id: state.view.agent.active_session_id.clone().unwrap(),
        revision: state.view.agent.message_actions.revision,
        index: state.view.agent.message_actions.indices[bubble].unwrap(),
    }
}

/// 读取离屏界面的可访问名称。
pub(super) fn has_label(board: &mut LitBoardApp, expected: &[&str]) -> bool {
    let (ctx, _) = offscreen(board);
    ctx.accessibility().nodes.iter().any(|(_, node)| node.label().is_some_and(|label| expected.contains(&label)))
}

/// 点击离屏控件，不触碰系统窗口。
pub(super) fn click_label(board: &mut LitBoardApp, labels: &[&str]) {
    let (mut ctx, mut view) = offscreen(board);
    let rect = ctx.accessibility().nodes.iter().find_map(|(_, node)| {
        (node.role() == cpui::accesskit::Role::Button && node.label().is_some_and(|label| labels.contains(&label)))
            .then(|| node.bounds()).flatten()
    }).unwrap_or_else(|| panic!("missing {labels:?}"));
    ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32 / 2.0, (rect.y0 + rect.y1) as f32 / 2.0));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut view, board);
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(&mut view, board);
}

/// 生成助手面板的离屏帧。
fn offscreen(board: &mut LitBoardApp) -> (cpui::Context, cpui::Offscreen) {
    board.state.view.right_panel = litboard_ui::RightPanelTab::AiAssistant;
    let mut ctx = cpui::Context::new(litboard_ui::litboard_light_theme());
    let mut view = cpui::Offscreen::new(1600., 900., 1.).unwrap();
    for _ in 0..4 { ctx.frame(&mut view, board); }
    (ctx, view)
}

/// 构造已存档的纯文本消息。
pub(super) fn message(role: &str, content: &str) -> ChatMessage {
    ChatMessage { role: role.into(), content: content.into(), ..Default::default() }
}
