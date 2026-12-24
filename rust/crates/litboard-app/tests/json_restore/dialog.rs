//! 离屏窗口测试恢复弹窗的取消与确认。

use super::support::{TestLibrary, assert_original};
use cpui::{Context, Key, Offscreen};
use litboard_app::LitBoardApp;
use litboard_ui::{install_translations, litboard_light_theme};

/// 验证恢复弹窗按退出键取消无写入，确认后持久化。
#[test]
fn restore_dialog_escape_cancels_without_writing() {
    let tmp = TestLibrary::new();
    tmp.seed();
    install_translations();
    let mut app = LitBoardApp::open_library(&tmp.0.join("cfg"), &tmp.0.join("lib")).unwrap();
    let mut theme = litboard_light_theme();
    theme.motion = 0.0;
    let mut ctx = Context::new(theme);
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).unwrap();
    app.state.import_local_files(&[tmp.backup()]);
    render_frames(&mut app, &mut ctx, &mut target);
    assert!(app.state.view.restore_json_prompt.is_some());
    ctx.input.push_key(Key::Escape);
    render_frames(&mut app, &mut ctx, &mut target);
    assert!(app.state.view.restore_json_prompt.is_none());
    assert_original(&app.state);
    app.state.import_local_files(&[tmp.backup()]);
    render_frames(&mut app, &mut ctx, &mut target);
    click_confirmation(&mut app, &mut ctx, &mut target);
    render_frames(&mut app, &mut ctx, &mut target);
    assert!(app.state.view.restore_json_prompt.is_none());
    assert_eq!(app.state.view.visible_papers[0].id.as_str(), "restored");
    drop(app);
    assert_eq!(tmp.open().view.visible_papers[0].id.as_str(), "restored");
}

/// 推进离屏渲染帧以刷新恢复弹窗。
fn render_frames(app: &mut LitBoardApp, ctx: &mut Context, target: &mut Offscreen) {
    for _ in 0..3 {
        ctx.frame(target, app);
    }
}

/// 定位恢复确认按钮并模拟点击。
fn click_confirmation(app: &mut LitBoardApp, ctx: &mut Context, target: &mut Offscreen) {
    let tree = ctx.accessibility();
    let button = tree.nodes.iter().find(|(_, n)| {
        n.role() == cpui::accesskit::Role::Button && n.label() == Some("替换并恢复")
    }).expect("restore confirmation button").1.bounds().unwrap();
    ctx.input.pointer = Some(((button.x0 + button.x1) as f32 / 2.0, (button.y0 + button.y1) as f32 / 2.0));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, app);
    ctx.input.pressed = false;
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(target, app);
    ctx.input.released = false;
}
