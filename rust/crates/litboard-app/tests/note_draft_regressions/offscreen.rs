//! 真实离屏输入与按钮事件回归。

use super::{LitBoardApp, seed_notes, select, stored, open_pdf};
use cpui::{Context, Key, Offscreen};
use litboard_ui::UiAction;

/// 用真实离屏点击定位文本输入框或按钮。
fn click_text(ctx: &mut Context, target: &mut Offscreen, app: &mut LitBoardApp, text: &str) {
    let tree = ctx.accessibility();
    let rect = tree.nodes.iter().filter(|(_, n)| n.label() == Some(text) || n.value() == Some(text))
        .filter_map(|(_, n)| n.bounds()).find(|r| r.x0 > 1100.).unwrap();
    ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32 / 2., (rect.y0 + rect.y1) as f32 / 2.));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
}

/// 准备隔离离屏窗口及详情编辑。
fn board() -> (tempfile::TempDir, LitBoardApp, Context, Offscreen) {
    let dir = tempfile::tempdir().unwrap();
    seed_notes(dir.path());
    litboard_ui::install_translations();
    let mut app = LitBoardApp::open_library(dir.path(), dir.path()).unwrap();
    select(&mut app.state, "a");
    app.state.view.notes_preview_mode = false;
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut target = Offscreen::new(1600., 1420., 1.).unwrap();
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    (dir, app, ctx, target)
}

/// 离屏真实输入触发防抖保存。
#[test]
fn detail_offscreen_typing_autosaves() {
    let (dir, mut app, mut ctx, mut target) = board();
    click_text(&mut ctx, &mut target, &mut app, "Original");
    ctx.input.text.push_str("NEW");
    ctx.frame(&mut target, &mut app);
    let entered = app.state.view.reader_workbench.detail_notes_draft.clone();
    assert!(entered.contains("NEW"));
    assert_eq!(stored(dir.path(), "first").content, "Original");
    std::thread::sleep(std::time::Duration::from_millis(550));
    ctx.frame(&mut target, &mut app);
    assert_eq!(stored(dir.path(), "first").content, entered);
}

/// 实际保存按钮连续两次提交，修改标签保护草稿。
#[test]
fn detail_offscreen_repeated_save_and_tag() {
    let (dir, mut app, mut ctx, mut target) = board();
    let mut content = "Original".to_owned();
    for text in ["First revision", "Second revision"] {
        click_text(&mut ctx, &mut target, &mut app, &content);
        ctx.input.text.push_str(text);
        ctx.frame(&mut target, &mut app);
        content = app.state.view.reader_workbench.detail_notes_draft.clone();
        assert!(content.contains(text));
        click_text(&mut ctx, &mut target, &mut app, "保存笔记");
        ctx.frame(&mut target, &mut app);
        assert_eq!(stored(dir.path(), "first").content, content);
    }
    app.state.view.reader_workbench.detail_tag_input = "Tag-A".into();
    ctx.frame(&mut target, &mut app);
    click_text(&mut ctx, &mut target, &mut app, &content);
    ctx.input.text.push_str("Tag draft");
    ctx.frame(&mut target, &mut app);
    content = app.state.view.reader_workbench.detail_notes_draft.clone();
    assert!(content.contains("Tag draft"));
    click_text(&mut ctx, &mut target, &mut app, "Tag-A");
    ctx.input.push_key(Key::Enter);
    ctx.frame(&mut target, &mut app);
    assert_eq!(stored(dir.path(), "first").content, content);
    assert_eq!(app.state.view.selected_paper().unwrap().tags, ["Tag-A"]);
}

/// PDF 文献笔记实际键入后防抖持久化。
#[test]
fn reader_offscreen_typing_autosaves() {
    let (dir, mut app, mut ctx, mut target) = board();
    open_pdf(&mut app.state);
    app.state.dispatch(UiAction::SelectWorkbenchNote("first".into()));
    app.state.view.reader_workbench.note_preview_mode = false;
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
    click_text(&mut ctx, &mut target, &mut app, "Original");
    ctx.input.text.push_str("Reader revision");
    ctx.frame(&mut target, &mut app);
    let entered = app.state.view.reader_workbench.note_draft_content.clone();
    assert!(entered.contains("Reader revision"));
    assert_eq!(stored(dir.path(), "first").content, "Original");
    std::thread::sleep(std::time::Duration::from_millis(550));
    ctx.frame(&mut target, &mut app);
    assert_eq!(stored(dir.path(), "first").content, entered);
}
