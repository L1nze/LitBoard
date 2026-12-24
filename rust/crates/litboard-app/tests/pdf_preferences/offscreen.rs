//! 离屏验证查找、笔记输入和 PDF 滚动位置。

use super::{open, seed};
use cpui::{Context, Key, Offscreen, Shortcut};
use litboard_app::LitBoardApp;
use litboard_library::WorkspaceService;
use litboard_types::PaperId;
use litboard_ui::{ReaderAction, UiAction};
use serde_json::json;

/// 用可访问文本定位离屏控件并点击。
fn click(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, text: &str, lower: bool) {
    let tree = ctx.accessibility();
    let mut nodes: Vec<_> = tree.nodes.iter().filter(|(_, node)| node.label() == Some(text) || node.value() == Some(text))
        .filter_map(|(_, node)| node.bounds()).filter(|rect| rect.y0 >= 0.0 && rect.y1 <= 1350.0).collect();
    nodes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let rect = if lower { nodes.last() } else { nodes.first() }.unwrap_or_else(|| panic!("missing input: {text}"));
    ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32 / 2., (rect.y0 + rect.y1) as f32 / 2.));
    (ctx.input.down, ctx.input.pressed) = (true, true);
    ctx.frame(target, app);
    (ctx.input.down, ctx.input.pressed, ctx.input.released) = (false, false, true);
    ctx.frame(target, app);
    ctx.input.released = false;
}

/// 模拟可能误触发缩放或翻页的按键。
fn verify_typing_keys(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp) {
    let (before_zoom, before_page) = (app.state.view.reader_tabs[0].zoom_pct, app.state.view.reader_tabs[0].page_index);
    for shortcut in [Shortcut::command('-'), Shortcut::command('0'), Shortcut::command('=')] {
        ctx.input.shortcuts.push(shortcut);
        ctx.frame(target, app);
    }
    ctx.input.keys.push(Key::PageDown);
    ctx.frame(target, app);
    assert_eq!((app.state.view.reader_tabs[0].zoom_pct, app.state.view.reader_tabs[0].page_index), (before_zoom, before_page));
}

/// 准备带笔记和查找文本的离屏阅读器。
fn input_board(root: &std::path::Path) -> (LitBoardApp, Context, Offscreen) {
    seed(root);
    let mut svc = WorkspaceService::open(root, root).unwrap();
    svc.upsert_note(serde_json::from_value(json!({"id":"note","paperId":"p","content":"Fixture note input","createdAt":1,"updatedAt":1})).unwrap());
    svc.save_incremental().unwrap().into_result().unwrap();
    let mut app = LitBoardApp::open_library(root, root).unwrap();
    app.state.dispatch(UiAction::SelectPaper(Some(PaperId::new("p").unwrap())));
    let id = open(&mut app.state, "main");
    app.state.dispatch(UiAction::SelectWorkbenchNote("note".into()));
    app.state.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id: id.clone(), zoom_pct: 82 }));
    app.state.dispatch(UiAction::Reader(ReaderAction::SearchInPage { tab_id: id, query: "Unreadable token".into() }));
    app.state.view.reader_tabs[0].excerpt_comment = "Fixture comment input".into();
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut target = Offscreen::new(1680., 1360., 1.).unwrap();
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    (app, ctx, target)
}

/// 在第二个查找框、批注和笔记中隔离按键。
#[test]
fn focused_reader_inputs_block_shortcuts() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, mut ctx, mut target) = input_board(dir.path());
    for toggle in ["Aa", "W"] { click(&mut ctx, &mut target, &mut app, toggle, false); }
    let find = &app.state.view.reader_tabs[0].find;
    assert!(find.case_sensitive && find.whole_word);
    for input in ["Unreadable token", "Fixture comment input", "Fixture note input"] {
        click(&mut ctx, &mut target, &mut app, input, true);
        assert!(app.state.view.reader_workbench.inline_text_focused || app.state.view.reader_tabs[0].pdf_input_focused);
        verify_typing_keys(&mut ctx, &mut target, &mut app);
    }
}

/// 同页滚动切回文献库时保存到当前附件。
#[test]
fn offscreen_scroll_saves_before_leaving_tab() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let svc = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    svc.set_read_position("readpos:p:main", &json!({"page":1,"scale":1.5,"zoom":150,"layout":"single","rotation":90,"scrollTop":65.0})).unwrap();
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    open(&mut app.state, "main");
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut target = Offscreen::new(1500., 850., 1.).unwrap();
    for _ in 0..3 { ctx.frame(&mut target, &mut app); }
    let tab = &app.state.view.reader_tabs[0];
    assert!((tab.scroll_y - 65.0).abs() < 1.0);
    ctx.input.pointer = Some((tab.viewport_origin[0] + 280.0, tab.viewport_origin[1] + 280.0));
    ctx.input.scroll = 115.0;
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    let y = app.state.view.reader_tabs[0].scroll_y;
    assert!(y > 65.0, "scroll position remained {y}");
    assert_eq!(app.state.view.reader_tabs[0].page_index, 0);
    app.state.dispatch(UiAction::SelectTab(None));
    let saved = svc.get_read_position("readpos:p:main").unwrap().unwrap();
    assert_eq!(saved["scrollTop"].as_f64(), Some(f64::from(y)));
    assert!(svc.get_read_position("readpos:p:supp").unwrap().is_none());
}
