//! 在 1280×820 窗口验证窄侧栏的输入、按钮和流式滚动。

use cpui::accesskit::{Node, Rect, Role};
use cpui::{App, Context, Key, Offscreen, Shortcut, Ui};
use litboard_app::AppState;
use litboard_ui::{
    AgentAction, AgentMessageView, RightPanelTab, UiAction, UiViewState,
    install_translations, litboard_light_theme, render_workspace,
};
use std::path::PathBuf;

#[path = "language.rs"]
mod language;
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
    assert!(input.width() > 310.0);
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
    assert!(assert_composer(&ctx, "停止").width() > 310.0);
}

#[test]
/// 检查侧栏两端宽度下的控件布局。
fn composer_resizes_without_overlapping_controls() {
    let (mut app, mut ctx, mut target) = panel();
    for width in [280.0, 460.0] {
        app.state.right_sidebar_width = width;
        for streaming in [true, false] {
            app.state.agent.is_streaming = streaming;
            render(&mut app, &mut ctx, &mut target);
            let rect = assert_composer(&ctx, if streaming { "停止" } else { "发送" });
            assert!(rect.width() >= f64::from(width) - 30.0);
        }
    }
}

#[test]
/// 验证工具栏点击直接触发切换。
fn toolbar_cycles_in_place_and_opens_only_the_model_picker() {
    let (mut app, mut ctx, mut target) = panel();
    app.state.agent.model_name = "deepseek/deepseek-flash".into();
    render(&mut app, &mut ctx, &mut target);
    click(&mut app, &mut ctx, &mut target, "自动批准", None);
    assert!(matches!(app.actions.pop(), Some(UiAction::CycleAgentPermissionMode)));
    click(&mut app, &mut ctx, &mut target, "推理 · 默认", None);
    assert!(matches!(app.actions.pop(), Some(UiAction::Agent(AgentAction::CycleReasoningEffort))));
    assert!(!app.state.agent.provider_picker_open);
    click(&mut app, &mut ctx, &mut target, "deepseek-flash", None);
    assert!(app.state.agent.provider_picker_open);
    render(&mut app, &mut ctx, &mut target);
    assert_composer(&ctx, "发送");
}

/// 在右栏唯一可见按钮中心点击。
fn click(app: &mut Panel, ctx: &mut Context, target: &mut Offscreen, text: &str, row_title: Option<&str>) {
    let nodes = &ctx.accessibility().nodes;
    let rail = bound(nodes, litboard_ui::research_view::t(app.state.language, "文献详情", "Details"));
    let row = row_title.map(|title| bound(nodes, title));
    let divider = nodes.iter().filter(|(_, n)| n.role() == Role::Splitter).filter_map(|(_, n)| n.bounds())
        .filter(|r| r.y0 <= rail.y0 && r.y1 >= rail.y1).max_by(|a, b| a.x1.total_cmp(&b.x1)).expect("missing right splitter");
    let panel = Rect::new(divider.x1, divider.y0, rail.x0, divider.y1);
    let mut matches = nodes.iter().filter(|(_, n)| n.role() == Role::Button && !n.is_disabled() && n.label() == Some(text))
        .filter_map(|(_, n)| n.bounds()).filter(|r| r.area() > 0.0 && r.intersect(panel) == *r)
        .filter(|r| row.is_none_or(|title| r.y0 < title.y1 && title.y0 < r.y1));
    let rect = matches.next().unwrap_or_else(|| panic!("missing visible {text} in {panel:?}"));
    assert!(matches.next().is_none(), "multiple visible {text} buttons in {panel:?}");
    ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32 / 2.0, (rect.y0 + rect.y1) as f32 / 2.0));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
}
#[test]
/// 验证最窄英文侧栏在高用量下可用。
fn narrow_english_toolbar_fits_large_usage() {
    let (mut app, mut ctx, mut target) = panel();
    app.state.language = litboard_ui::UiLanguage::EnUs;
    app.state.agent.permission_mode = "权限：完全访问".into();
    app.state.agent.total_tokens = 1_200_000;
    app.state.right_sidebar_width = 280.0;
    render(&mut app, &mut ctx, &mut target);
    let tree = ctx.accessibility();
    let usage = bound(&tree.nodes, "1.2M tok");
    let full = bound(&tree.nodes, "Full access");
    let effort = bound(&tree.nodes, "Effort · Default");
    let compact = bound(&tree.nodes, "Compact");
    assert!(full.x1 <= effort.x0 && effort.x1 <= compact.x0 && compact.x1 <= usage.x0);
    assert!(usage.x1 < 1280.0 && usage.width() >= 42.0, "{usage:?}");
}

#[test]
/// 删除按钮只操作目标行，取消不触发会话切换。
fn history_delete_requires_inline_confirmation() {
    let (mut app, mut ctx, mut target) = panel();
    app.state.agent.history_open = true;
    app.state.right_sidebar_width = 280.0;
    app.state.agent.sessions = (0..12).map(|n| litboard_ui::AgentSessionSummaryView {
        id: format!("s{n}"), title: format!("第{n}条很长很长的会话标题用于侧栏测试"),
        msg_count: 123, updated_at: String::new(),
    }).collect();
    render(&mut app, &mut ctx, &mut target);
    let first_title = app.state.agent.sessions[0].title.clone();
    let trash = bound(&ctx.accessibility().nodes, "删除会话");
    assert!(trash.x1 < 1280.0);
    click(&mut app, &mut ctx, &mut target, "删除会话", Some(&first_title));
    assert_eq!(app.state.agent.pending_history_delete, ["s0"]);
    render(&mut app, &mut ctx, &mut target);
    click(&mut app, &mut ctx, &mut target, "取消", Some(&first_title));
    assert!(app.state.agent.pending_history_delete.is_empty());
    assert!(app.actions.is_empty());
    render(&mut app, &mut ctx, &mut target);
    click(&mut app, &mut ctx, &mut target, "删除会话", Some(&first_title));
    render(&mut app, &mut ctx, &mut target);
    click(&mut app, &mut ctx, &mut target, "移入回收站", Some(&first_title));
    assert!(matches!(&app.actions[..], [UiAction::Agent(AgentAction::DeleteSessions(ids))] if ids == &["s0"]));
    assert!(app.state.agent.history_open);
}

#[test]
/// 批量删除必须再次确认数量。
fn bulk_history_delete_confirms_selection() {
    let (mut app, mut ctx, mut target) = panel();
    app.state.agent.history_open = true;
    app.state.agent.model_name = "deepseek/deepseek-flash".into();
    app.state.agent.active_session_id = Some("1".into());
    app.state.agent.sessions = ["对照样本与研究方法", "论文局限与未来方向", "文献整理"].iter()
        .enumerate().map(|(i, title)| litboard_ui::AgentSessionSummaryView {
            id: i.to_string(), title: title.to_string(), msg_count: 26 - i * 9, updated_at: String::new(),
        }).collect();
    render(&mut app, &mut ctx, &mut target);
    save_png(&target, "history");
    let ids: Vec<_> = app.state.agent.sessions.iter().map(|s| s.id.clone()).collect();
    assert!(!ids.is_empty());
    for text in ["多选", "全选", "删除所选", "移入回收站"] {
        render(&mut app, &mut ctx, &mut target);
        assert!(app.actions.is_empty(), "{text} {:?}", app.actions);
        click(&mut app, &mut ctx, &mut target, text, None);
    }
    assert!(matches!(&app.actions[..], [UiAction::Agent(AgentAction::DeleteSessions(list))] if list == &ids));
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
    save_png(&target, "panel");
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
    assert!(input.height() >= 60.0 && input.width() >= 250.0, "{input:?}");
    assert!(tokens.width() >= 36.0, "{tokens:?}");
    let reasoning = bound(&tree.nodes, "推理 · 默认");
    let compact = bound(&tree.nodes, "压缩");
    for bounds in [tokens, button, permission, reasoning, compact] {
        assert!(bounds.x0 >= input.x0 - 6.0 && bounds.x1 <= input.x1 + 6.0, "{bounds:?} outside {input:?}");
        assert!(bounds.y0 >= input.y1 && bounds.y1 < 820.0, "{bounds:?} outside controls row");
    }
    assert!(button.y1 <= permission.y0);
    assert!(permission.x1 <= reasoning.x0 && reasoning.x1 <= compact.x0 && compact.x1 <= tokens.x0);
    assert!(tree.nodes.iter().all(|(_, n)| n.label() != Some("向量索引")));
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
fn save_png(target: &Offscreen, name: &str) {
    let path: PathBuf = std::env::temp_dir().join(format!("litboard-ai-{name}-{}.png", std::process::id()));
    let snap = target.snapshot();
    let mut png = png::Encoder::new(std::fs::File::create(&path).unwrap(), snap.width, snap.height);
    png.set_color(png::ColorType::Rgba);
    let pixels: Vec<u8> = snap.pixels.iter().flat_map(|p| {
        [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]
    }).collect();
    png.write_header().unwrap().write_image_data(&pixels).unwrap();
    println!("{} ({}×{})", path.display(), snap.width, snap.height);
}
