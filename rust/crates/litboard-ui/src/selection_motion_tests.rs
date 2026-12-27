//! 使用离屏时钟验证导航反馈的帧数、打断和减弱模式。

use super::*;
use cpui::{App, Context, FrameOutput, Offscreen, Theme};
use std::time::{Duration, Instant};

struct Probe {
    active: bool,
    progress: f32,
}

impl App for Probe {
    /// 记录并绘制真实的选中反馈。
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let palette = UiPalette::for_preset(crate::ThemePreset::DEFAULT_LIGHT);
        self.progress = selection_progress(ui, self.active);
        ui.row().size(60, 30).bg(selection_fill(palette.accent_soft, self.progress)).children(|ui| {
            navigation_mark(ui, 9.0, self.progress, &palette);
        });
    }
}

struct Desk {
    ctx: Context,
    target: Offscreen,
    app: Probe,
    now: Instant,
}

impl Desk {
    /// 建立固定尺寸的离屏界面。
    fn new(theme: Theme, active: bool) -> Self {
        Self { ctx: Context::new(theme), target: Offscreen::new(96.0, 48.0, 1.0).unwrap(),
            app: Probe { active, progress: 0.0 }, now: Instant::now() }
    }

    /// 推进一次可重复的动画帧。
    fn frame(&mut self, milliseconds: u64) -> FrameOutput {
        self.now += Duration::from_millis(milliseconds);
        self.ctx.input.time = Some(self.now);
        self.ctx.frame(&mut self.target, &mut self.app)
    }
}

/// 初始无闪动，切换结束后停止绘制。
#[test]
fn selection_motion_settles_with_zero_damage() {
    let mut desk = Desk::new(crate::litboard_light_theme(), true);
    assert!(!desk.frame(0).repaint);
    assert_eq!(desk.app.progress, 1.0);

    desk.app.active = false;
    assert!(desk.frame(16).repaint);
    assert!(desk.app.progress > 0.0 && desk.app.progress < 1.0);
    for _ in 0..7 { desk.frame(16); }
    assert_eq!(desk.app.progress, 0.0);
    let idle = desk.frame(16);
    assert!(!idle.repaint);
    assert!(idle.wake.is_none());
    assert_eq!(idle.damaged, 0.0);
}

/// 反选从当前过渡值接续。
#[test]
fn selection_motion_can_reverse_mid_frame_sequence() {
    let mut desk = Desk::new(crate::litboard_dark_theme(), false);
    desk.frame(0);
    desk.app.active = true;
    desk.frame(16);
    desk.frame(16);
    let switched = desk.app.progress;
    desk.app.active = false;
    desk.frame(16);
    assert!(desk.app.progress > 0.0 && desk.app.progress < switched);
}

/// 分类禁用、全局关闭及失焦均立即结算。
#[test]
fn selection_motion_snaps_when_disabled_or_unfocused() {
    let base = crate::litboard_light_theme();
    let no_feedback = base.with_motion_effect(MotionEffect::Feedback, false);
    for (theme, focused) in [(Theme { motion: 0.0, ..base }, true), (no_feedback, true), (base, false)] {
        let mut desk = Desk::new(theme, false);
        desk.ctx.set_window_focused(focused);
        desk.frame(0);
        desk.app.active = true;
        assert!(!desk.frame(16).repaint);
        assert_eq!(desk.app.progress, 1.0);
    }
}
