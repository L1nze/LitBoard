//! 在 1280×820 窗口验证窄侧栏的输入、按钮和流式滚动。

use cpui::accesskit::{Node, Rect, Role};
use cpui::{App, Context, Key, Offscreen, Shortcut, Ui};
use litboard_app::AppState;
use litboard_ui::{
    AgentAction, AgentMessageView, RightPanelTab, UiAction, UiViewState,
    install_translations, litboard_light_theme, render_workspace,
};
use std::path::PathBuf;

struct Panel {
    state: UiViewState,
    actions: Vec<UiAction>,
}

impl App for Panel {
    /// 渲染正常工作区并记录界面动作。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.actions.extend(render_workspace(ui, &mut self.state));
    }
}

#[test]
/// 验证窄面板布局和多行输入快捷键。
fn multiline_composer_fits_narrow_sidebar_and_submits() {
    let (mut app, mut ctx, mut target) = panel();
    render(&mut app, &mut ctx, &mut target);
    let input = assert_composer(&ctx, "发送");
    assert!((app.state.right_sidebar_width - 360.0).abs() < 1.0);
    ctx.input.pointer = Some((input.x0 as f32 + 15.0, input.y1 as f32 - 9.0));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut app);
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(&mut target, &mut app);
    ctx.input.shift = true;
    ctx.input.push_shortcut(Shortcut::new(Key::Enter).shift());
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.agent.draft_input.matches('\n').count(), 2);
    assert!(app.actions.is_empty(), "{:?}", app.actions);
    ctx.input.shift = false;
    let expected = app.state.agent.draft_input.trim().to_owned();
    send_key(&mut ctx);
    ctx.frame(&mut target, &mut app);
    let sent = app.actions.pop();
    assert!(matches!(&sent, Some(UiAction::SendAgentPrompt(text)) if text == &expected), "{sent:?}");
    assert_queue(&mut app, &mut ctx, &mut target);
    app.state.right_sidebar_width = 340.0;
    render(&mut app, &mut ctx, &mut target);
    assert_composer(&ctx, "停止");
}

/// 验证快捷排队遵守生成期间的设置。
fn assert_queue(app: &mut Panel, ctx: &mut Context, target: &mut Offscreen) {
    app.state.agent.is_streaming = true;
    app.state.agent.draft_input = "排队文本".into();
    app.state.settings.allow_steering = false;
    send_key(ctx);
    ctx.frame(target, app);
    assert!(app.actions.is_empty());
    assert_eq!(app.state.agent.draft_input, "排队文本");
    app.state.settings.allow_steering = true;
    send_key(ctx);
    ctx.frame(target, app);
    assert!(matches!(app.actions.pop(), Some(UiAction::Agent(AgentAction::EnqueueSteering(text))) if text == "排队文本"));
}

#[test]
/// 验证跟随、手动暂停及滚回底部恢复。
fn streaming_scroll_follows_until_the_user_scrolls_away() {
    let (mut app, mut ctx, mut target) = panel();
    app.state.agent.is_streaming = true;
    grow(&mut app, 4);
    render(&mut app, &mut ctx, &mut target);
    let original = app.state.agent.message_scroll.metrics();
    assert!(original.offset > 100.0, "{original:?}");
    grow(&mut app, 12);
    render(&mut app, &mut ctx, &mut target);
    assert!(app.state.agent.message_scroll.metrics().offset > original.offset + 100.0);
    ctx.input.pointer = Some((1100.0, 280.0));
    ctx.input.scroll = -220.0;
    ctx.frame(&mut target, &mut app);
    render(&mut app, &mut ctx, &mut target);
    let paused = app.state.agent.message_scroll.metrics();
    assert!(!app.state.agent.message_scroll.auto_scroll_bottom, "{paused:?}");
    grow(&mut app, 10);
    render(&mut app, &mut ctx, &mut target);
    assert!((app.state.agent.message_scroll.metrics().offset - paused.offset).abs() < 1.0);
    ctx.input.scroll = 10_000.0;
    ctx.frame(&mut target, &mut app);
    render(&mut app, &mut ctx, &mut target);
    assert!(app.state.agent.message_scroll.auto_scroll_bottom);
    assert_composer(&ctx, "停止");
    save_png(&target);
}

/// 创建宽度固定的离屏聊天工作区。
fn panel() -> (Panel, Context, Offscreen) {
    install_translations();
    let mut state = AppState::with_synthetic_count(1).view;
    state.right_panel = RightPanelTab::AiAssistant;
    state.right_sidebar_collapsed = false;
    state.right_sidebar_width = 360.0;
    state.agent.active_session_id = Some("offscreen".into());
    state.agent.api_key_configured = true;
    state.agent.model_name = "超长模型名称 deepseek-research-plus-2026".into();
    state.agent.permission_mode = "权限：自动批准".into();
    state.agent.total_tokens = 5600;
    state.agent.draft_input = "请按研究方法整理这些文献。\n补充背景与主要结论。".into();
    state.agent.messages = (0..24).map(|i| AgentMessageView {
        role: if i % 2 == 0 { "user" } else { "assistant" }.into(),
        content: format!("第 {} 条消息：对照样本、研究方法和论文局限。", i + 1),
        reasoning: None, tool_calls: Vec::new(),
    }).collect();
    (Panel { state, actions: Vec::new() }, Context::new(litboard_light_theme()),
        Offscreen::new(1280.0, 820.0, 1.0).unwrap())
}

/// 比较输入框和工具栏控件的真实边界。
fn assert_composer(ctx: &Context, action: &str) -> Rect {
    let tree = ctx.accessibility();
    let input = tree.nodes.iter().find(|(_, n)| n.role() == Role::MultilineTextInput).unwrap().1.bounds().unwrap();
    let tokens = bound(&tree.nodes, "5.6k tok");
    let button = bound(&tree.nodes, action);
    let permission = bound(&tree.nodes, "自动批准");
    assert!(input.width() > 310.0 && input.height() >= 60.0, "{input:?}");
    assert!(tokens.width() >= 36.0, "{tokens:?}");
    for bounds in [tokens, button, permission] {
        assert!(bounds.x0 >= input.x0 && bounds.x1 <= input.x1 + 1.0, "{bounds:?} outside {input:?}");
        assert!(bounds.y0 >= input.y1 && bounds.y1 < 820.0, "{bounds:?} outside controls row");
    }
    assert!(button.x0 >= tokens.x1, "{button:?} overlaps {tokens:?}");
    input
}

/// 按可访问文本定位控件的屏幕矩形。
fn bound(nodes: &[(cpui::accesskit::NodeId, Node)], text: &str) -> Rect {
    nodes.iter().find(|(_, n)| n.label() == Some(text) || n.value() == Some(text))
        .unwrap_or_else(|| panic!("missing {text}")).1.bounds().unwrap()
}

/// 模拟平台对应的发送组合键。
fn send_key(ctx: &mut Context) {
    ctx.input.command = true;
    ctx.input.push_shortcut(Shortcut::command(Key::Enter));
}

/// 渲染并读取稳定后的滚动数据。
fn render(app: &mut Panel, ctx: &mut Context, target: &mut Offscreen) {
    for _ in 0..3 { ctx.frame(target, app); }
}

/// 模拟换段的流式文本增量。
fn grow(app: &mut Panel, paragraphs: usize) {
    app.state.agent.streaming_text.push_str(
        &"综合结论：各项研究在样本规模与测量方法上有所差异。\n\n".repeat(paragraphs),
    );
}

/// 保存离屏截图供人工检视。
fn save_png(target: &Offscreen) {
    let path: PathBuf = std::env::temp_dir().join(format!("litboard-ai-panel-{}.png", std::process::id()));
    let snap = target.snapshot();
    let mut png = png::Encoder::new(std::fs::File::create(&path).unwrap(), snap.width, snap.height);
    png.set_color(png::ColorType::Rgba);
    let pixels: Vec<u8> = snap.pixels.iter().flat_map(|p| {
        [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]
    }).collect();
    png.write_header().unwrap().write_image_data(&pixels).unwrap();
    println!("{} ({}×{})", path.display(), snap.width, snap.height);
}
