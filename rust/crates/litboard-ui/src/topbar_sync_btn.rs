//! 顶栏同步按钮：同步中按顺时针平滑旋转双箭头，空闲时静止且不触发重绘。

use crate::theme::{UiLanguage, UiPalette};
use crate::UiViewState;
use cpui::{Color, CursorIcon, LineCap, Painter, Path, StrokeStyle, Ui};
use std::f32::consts::TAU;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const SYNC_FRAME_INTERVAL: Duration = Duration::from_millis(33);
const ARC_SEGMENTS: usize = 12;
const ARC_SPAN: f32 = 2.15;

/// 渲染顶栏同步按钮，同步中启用旋转动画与停止提示。
pub(super) fn render(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) -> bool {
    let syncing = state.settings.sync_running;
    let angle = if syncing {
        ui.request_repaint_after(SYNC_FRAME_INTERVAL);
        current_sync_angle()
    } else {
        0.0
    };
    let bg = if syncing { palette.accent_soft } else { Color::hex(0).alpha(0.0) };
    let fg = if syncing { palette.accent_text } else { palette.text_secondary };
    let tip = sync_tooltip(&state.sync_status, syncing, state.language);
    let (_, resp) = ui.row().size(26, 26).center().rounded(6).bg(bg)
        .hover(|s| s.bg(palette.surface_2)).active(|s| s.opacity(0.84))
        .children_with_response(|ui| {
            ui.canvas(15, 15).pointer_events_none().paint(|p| draw_sync_arrows(p, angle, fg));
        });
    ui.tooltip(&resp, tip);
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    resp.clicked()
}

/// 根据同步状态和语言生成按钮悬停提示文案。
pub(super) fn sync_tooltip(status: &str, syncing: bool, language: UiLanguage) -> String {
    if !syncing { return status.to_owned(); }
    match language {
        UiLanguage::ZhCn => format!("{status}（点击停止同步）"),
        UiLanguage::EnUs => format!("{status} (Click to stop sync)"),
    }
}

/// 获取当前单调时钟对应的旋转角度（约每秒一圈）。
fn current_sync_angle() -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    sync_angle_radians(START.get_or_init(Instant::now).elapsed())
}

/// 将经过时长换算为顺时针旋转弧度。
fn sync_angle_radians(elapsed: Duration) -> f32 {
    (elapsed.as_secs_f32() * TAU) % TAU
}

/// 绘制对称双循环箭头，并按给定弧度顺时针旋转。
fn draw_sync_arrows(p: &mut Painter<'_>, angle: f32, color: Color) {
    let (cx, cy, r) = (7.5_f32, 7.5_f32, 4.8_f32);
    let style = StrokeStyle::new(1.45).cap(LineCap::Round);
    for base in [angle - 2.35, angle + 0.79] {
        let mut path = Path::new();
        for i in 0..=ARC_SEGMENTS {
            let theta = base + ARC_SPAN * (i as f32 / ARC_SEGMENTS as f32);
            let (x, y) = (cx + r * theta.cos(), cy + r * theta.sin());
            if i == 0 { path.move_to(x, y); } else { path.line_to(x, y); }
        }
        p.stroke_path(&path, style, color);
        draw_arrow_head(p, cx, cy, r, base + ARC_SPAN, color);
    }
}

/// 在圆弧顺时针末端绘制双翼箭头。
fn draw_arrow_head(p: &mut Painter<'_>, cx: f32, cy: f32, r: f32, end: f32, color: Color) {
    let (nx, ny) = (end.cos(), end.sin());
    let (tx, ty) = (-ny, nx);
    let (tip_x, tip_y) = (cx + r * nx, cy + r * ny);
    let (bx, by) = (tip_x - tx * 2.4, tip_y - ty * 2.4);
    p.line((bx + nx * 1.8, by + ny * 1.8), (tip_x, tip_y), 1.45, color);
    p.line((bx - nx * 1.8, by - ny * 1.8), (tip_x, tip_y), 1.45, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 验证仅在同步中追加停止提示文案。
    #[test]
    fn tooltip_appends_stop_hint_only_when_syncing() {
        assert_eq!(sync_tooltip("同步中", false, UiLanguage::ZhCn), "同步中");
        assert_eq!(sync_tooltip("同步中", true, UiLanguage::ZhCn), "同步中（点击停止同步）");
        assert_eq!(sync_tooltip("Syncing", true, UiLanguage::EnUs), "Syncing (Click to stop sync)");
    }

    /// 验证旋转角度按每秒一圈顺时针递增。
    #[test]
    fn angle_rotates_one_revolution_per_second() {
        assert!((sync_angle_radians(Duration::from_millis(0)) - 0.0).abs() < 1e-4);
        assert!((sync_angle_radians(Duration::from_millis(250)) - TAU * 0.25).abs() < 1e-4);
        assert!((sync_angle_radians(Duration::from_millis(500)) - TAU * 0.5).abs() < 1e-4);
        assert!((sync_angle_radians(Duration::from_millis(1000)) - 0.0).abs() < 1e-4);
    }
}
