//! 用离屏工作台复现助手编辑区与文献库快捷键的焦点冲突。

use cpui::{App, Context, Key, Offscreen, Shortcut, Ui, accesskit::{Rect, Role}};
use litboard_app::AppState;
use litboard_ui::ai_state::{AgentMessageEdit, AgentMessageKey};
use litboard_ui::{AgentMessageView, RightPanelTab, UiAction, UiViewState};

struct Board {
    state: UiViewState,
    actions: Vec<UiAction>,
}

impl App for Board {
    /// 渲染工作台并记录待分发动作。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.actions.extend(litboard_ui::render_workspace(ui, &mut self.state));
    }
}

struct OffscreenBoard {
    board: Board,
    ctx: Context,
    target: Offscreen,
}

impl OffscreenBoard {
    /// 准备隔离文献和一条合成会话消息。
    fn new() -> Self {
        litboard_ui::install_translations();
        let mut state = AppState::with_synthetic_count(3).view;
        state.selected_row = Some(0);
        state.right_sidebar_collapsed = false;
        state.right_panel = RightPanelTab::AiAssistant;
        state.agent.api_key_configured = true;
        state.agent.active_session_id = Some("synthetic".into());
        state.settings.shortcut_pdf_only = "Ctrl+Alt+P".into();
        state.settings.shortcut_bibkey = "Ctrl+Alt+B".into();
        state.agent.messages.push(AgentMessageView {
            role: "user".into(), content: "合成历史".into(), reasoning: None, tool_calls: vec![],
        });
        state.agent.message_actions.indices = vec![Some(0)];
        Self {
            board: Board { state, actions: vec![] },
            ctx: Context::new(litboard_ui::litboard_light_theme()),
            target: Offscreen::new(1600., 900., 1.).unwrap(),
        }
    }

    /// 推进一帧离屏界面。
    fn frame(&mut self) {
        self.ctx.frame(&mut self.target, &mut self.board);
    }

    /// 点击真实多行输入框并检查焦点。
    fn click_input(&mut self, value: &str) {
        for _ in 0..3 { self.frame(); }
        let snapshot = self.ctx.accessibility();
        let (id, node) = snapshot.nodes.iter().find(|(_, node)| {
            node.role() == Role::MultilineTextInput && node.value().unwrap_or_default() == value
        }).unwrap();
        let (id, r) = (*id, node.bounds().unwrap());
        self.click(r);
        assert_eq!(self.ctx.accessibility().focus, id);
        self.board.actions.clear();
    }

    /// 发送合成鼠标点击。
    fn click(&mut self, r: Rect) {
        self.ctx.input.pointer = Some(((r.x0 + r.x1) as f32 / 2., (r.y0 + r.y1) as f32 / 2.));
        self.ctx.input.down = true;
        self.ctx.input.pressed = true;
        self.frame();
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.frame();
    }

    /// 投递与窗口字符键相同的输入。
    fn type_char(&mut self, ch: char) {
        let shortcut = if ch == '?' { Shortcut::new('/').shift() } else { Shortcut::new(ch) };
        self.ctx.input.text.push(ch);
        self.shortcut(shortcut);
    }

    /// 投递快捷键及当前修饰键。
    fn shortcut(&mut self, shortcut: Shortcut) {
        self.ctx.input.command = shortcut.mods.ctrl || shortcut.mods.cmd;
        self.ctx.input.shift = shortcut.mods.shift;
        self.ctx.input.push_shortcut(shortcut);
        self.frame();
        self.ctx.input.command = false;
        self.ctx.input.shift = false;
    }

    /// 以交付给控件的文本模拟粘贴。
    fn paste(&mut self, text: &str) {
        self.ctx.input.push_shortcut(Shortcut::command('v'));
        self.ctx.input.text.push_str(text);
        self.frame();
    }

    /// 打开指定会话消息的编辑草稿。
    fn begin_edit(&mut self) {
        let panel = &mut self.board.state.agent;
        panel.message_actions.edit = Some(AgentMessageEdit {
            key: AgentMessageKey {
                session_id: "synthetic".into(), revision: panel.message_actions.revision, index: 0,
            },
            text: "合成历史".into(),
        });
        self.click_input("合成历史");
    }

    /// 读取当前历史消息草稿。
    fn history_draft(&self) -> &str {
        &self.board.state.agent.message_actions.edit.as_ref().unwrap().text
    }

    /// 确认输入未向文献库分发动作。
    fn assert_library_idle(&self) {
        let view = &self.board.state;
        assert_eq!(view.selected_row, Some(0));
        assert!(view.gov.checked_ids.is_empty());
        assert!(!view.search_focused && view.search_query.is_empty());
        assert!(!view.add_dialog_open && !view.gov.shortcuts_open);
        assert!(!view.gov.bibkey_search_open && !view.detail_drawer_open);
        assert!(self.board.actions.is_empty(), "{:?}", self.board.actions);
    }

    /// 点击文献首行并确认编辑框失焦。
    fn click_first_paper(&mut self) {
        let title = &self.board.state.visible_papers[0].title;
        let tree = self.ctx.accessibility();
        let rect = tree.nodes.iter().find_map(|(_, node)| {
            (node.label() == Some(title) || node.value() == Some(title)).then(|| node.bounds()).flatten()
        }).expect("文献首行应可点击");
        self.click(rect);
        assert!(!self.board.state.agent.editor_focused);
        self.board.actions.clear();
    }
}

/// 主输入保留文本、中文上屏和发送。
#[test]
fn composer_typing_isolated_from_library() {
    let mut board = OffscreenBoard::new();
    board.click_input("");
    for ch in "nsejkx/?".chars() {
        board.type_char(ch);
        board.assert_library_idle();
    }
    assert_eq!(board.board.state.agent.draft_input, "nsejkx/?");
    board.shortcut(Shortcut::command('a'));
    board.paste("粘贴 nsejkx/?");
    assert_eq!(board.board.state.agent.draft_input, "粘贴 nsejkx/?");
    board.shortcut(Shortcut::new(Key::Enter).shift());
    assert_eq!(board.board.state.agent.draft_input, "粘贴 nsejkx/?\n");
    board.ctx.input.preedit.push_str("zhongwen");
    board.shortcut(Shortcut::new(Key::Enter));
    assert_eq!(board.board.state.agent.draft_input, "粘贴 nsejkx/?\n");
    board.ctx.input.preedit.clear();
    board.ctx.input.text.push_str("中文？");
    board.frame();
    board.assert_library_idle();
    board.shortcut(Shortcut::new(Key::Enter));
    assert!(board.board.state.agent.draft_input.is_empty());
    assert_eq!(board.board.actions, [UiAction::SendAgentPrompt("粘贴 nsejkx/?\n中文？".into())]);
}

/// 历史编辑保护选择并保留文本操作。
#[test]
fn history_typing_isolated_from_library() {
    let mut board = OffscreenBoard::new();
    board.begin_edit();
    board.shortcut(Shortcut::command('a'));
    for ch in "nsejkx/?".chars() {
        board.type_char(ch);
        board.assert_library_idle();
    }
    assert_eq!(board.history_draft(), "nsejkx/?");
    board.shortcut(Shortcut::new(Key::Enter));
    board.paste("历史粘贴 nsejkx/?");
    board.shortcut(Shortcut::new(Key::Left));
    board.shortcut(Shortcut::new(Key::Delete));
    board.shortcut(Shortcut::new(Key::Up).shift());
    board.shortcut(Shortcut::new('p').ctrl().alt());
    board.shortcut(Shortcut::new('b').ctrl().alt());
    assert_eq!(board.history_draft(), "nsejkx/?\n历史粘贴 nsejkx/");
    board.assert_library_idle();
    board.click_input("");
    board.type_char('x');
    assert_eq!(board.board.state.agent.draft_input, "x");
    assert_eq!(board.history_draft(), "nsejkx/?\n历史粘贴 nsejkx/");
    board.assert_library_idle();
}

/// 回到文献表即恢复内置和自定义键位。
#[test]
fn leaving_assistant_input_restores_library_shortcuts() {
    let mut board = OffscreenBoard::new();
    board.click_input("");
    board.type_char('j');
    board.assert_library_idle();
    board.click_first_paper();
    board.type_char('j');
    assert_eq!(board.board.state.selected_row, Some(1));
    board.shortcut(Shortcut::new('p').ctrl().alt());
    assert_eq!(board.board.state.search_query, "has:pdf");
    board.shortcut(Shortcut::new('b').ctrl().alt());
    assert!(board.board.state.gov.bibkey_search_open);
    assert_eq!(board.board.state.agent.draft_input, "j");
}

/// 切换侧栏后即恢复文献库快捷键。
#[test]
fn hiding_focused_assistant_restores_library_shortcuts() {
    let mut board = OffscreenBoard::new();
    board.begin_edit();
    board.type_char('n');
    board.assert_library_idle();
    board.board.state.right_panel = RightPanelTab::Detail;
    board.type_char('n');
    assert!(board.board.state.add_dialog_open);
    assert!(board.history_draft().contains('n'));
}
