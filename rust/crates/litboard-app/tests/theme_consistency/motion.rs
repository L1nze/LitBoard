//! 验证减少动态效果可操作、持久化，以及导航点击的离屏反馈。

use super::*;
use litboard_ui::{LibraryLocation, LibraryScope, UiAction, WorkspaceAction};

/// 点选开关并验证跨主题和重启的状态。
#[test]
fn reduce_motion_preference_survives_dark_mode_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    write_preferences(dir.path(), "light-everforest", "light");
    let mut desk = Desktop::open(dir.path(), false);
    assert!(desk.ctx.theme().motion > 0.0);
    desk.open_preferences();
    desk.click(desk.bounds("减少动态效果"));
    assert!(desk.app.inner.state.view.settings.reduce_motion);
    assert_eq!(desk.ctx.theme().motion, 0.0);
    desk.click(desk.bounds("深色"));
    assert!(desk.ctx.theme().is_dark());
    assert_eq!(desk.ctx.theme().motion, 0.0);
    drop(desk);

    let mut restarted = Desktop::open(dir.path(), false);
    assert!(restarted.app.inner.state.view.settings.reduce_motion);
    assert!(restarted.ctx.theme().is_dark());
    assert_eq!(restarted.ctx.theme().motion, 0.0);
    restarted.open_preferences();
    restarted.click(restarted.bounds("减少动态效果"));
    assert!(restarted.ctx.theme().motion > 0.0);
    assert!(!load_settings(dir.path(), dir.path()).reduce_motion);
}

/// 系统明暗切换保留动效偏好与滚动策略。
#[test]
fn system_appearance_keeps_motion_preference_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    write_preferences(dir.path(), "auto", "system");
    let mut desk = Desktop::open(dir.path(), false);
    desk.open_preferences();
    for reduced in [true, false] {
        desk.click(desk.bounds("减少动态效果"));
        for dark in [true, false] {
            desk.ctx.set_system_dark(dark);
            desk.render();
            let theme = desk.ctx.theme();
            assert_eq!(theme.is_dark(), dark);
            assert_eq!(theme.motion == 0.0, reduced);
            assert!(!theme.motion_enabled(cpui::MotionEffect::Scroll));
        }
    }
}

/// 验证范围即时切换并按需保存过程帧。
#[test]
fn navigation_motion_changes_scope_before_the_transition_finishes() {
    let app = LitBoardApp::with_synthetic_count(36);
    let mut desk = Desktop::with_app(app, (1280.0, 820.0), false);
    assert_eq!(desk.app.inner.state.view.scope, LibraryScope::All);
    let target = desk.bounds("未分类");
    capture_transition(&mut desk, target, "scope", |desk| {
        assert_eq!(desk.app.inner.state.view.scope, LibraryScope::Unfiled);
    });
}

/// 验证按下标签后立即挂载目标文献库。
#[test]
fn navigation_motion_switches_tabs_without_waiting_for_the_fade() {
    let mut app = LitBoardApp::with_synthetic_count(36);
    let original = app.state.view.workspace.active().cloned().unwrap();
    let recent = LibraryLocation::Scope(LibraryScope::Recent);
    app.state.dispatch(UiAction::Workspace(WorkspaceAction::OpenLocation(recent)));
    assert_ne!(app.state.view.workspace.active(), Some(&original));
    let mut desk = Desktop::with_app(app, (1280.0, 820.0), false);
    let target = desk.ctx.accessibility().nodes.iter().map(|(_, node)| node)
        .filter(|n| n.value() == Some("全部文献") || n.label() == Some("全部文献"))
        .filter_map(|n| n.bounds()).find(|r| r.y1 < 80.0 && r.x0 > 250.0).unwrap();
    capture_transition(&mut desk, target, "tabs", |desk| {
        assert_eq!(desk.app.inner.state.view.workspace.active(), Some(&original));
        assert_eq!(desk.app.inner.state.view.scope, LibraryScope::All);
    });
}

/// 点击真实控件并按需保存过程帧。
fn capture_transition(desk: &mut Desktop, target: Rect, name: &str, verify: impl FnOnce(&Desktop)) {
    desk.capture(&format!("motion-{name}-00"));
    dispatch_click(desk, target);
    verify(desk);
    desk.ctx.input.pointer = None;
    for i in 1..=9 {
        step(desk, 16);
        desk.capture(&format!("motion-{name}-{i:02}"));
    }
}

/// 执行实际离屏鼠标按下及抬起。
fn dispatch_click(desk: &mut Desktop, rect: Rect) {
    desk.ctx.input.pointer = Some((((rect.x0 + rect.x1) / 2.0) as f32, ((rect.y0 + rect.y1) / 2.0) as f32));
    desk.ctx.input.pressed = true;
    desk.ctx.input.down = true;
    step(desk, 16);
    desk.ctx.input.pressed = false;
    desk.ctx.input.down = false;
    desk.ctx.input.released = true;
    step(desk, 16);
    desk.ctx.input.released = false;
}

/// 按固定时长推进一次工作区帧。
fn step(desk: &mut Desktop, millis: u64) {
    let time = desk.ctx.input.time.unwrap();
    desk.ctx.input.time = Some(time + Duration::from_millis(millis));
    desk.ctx.frame(&mut desk.target, &mut desk.app);
}
