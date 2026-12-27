//! 提供导航状态共用的颜色过渡、选中标记和工具轨按钮。

use crate::UiPalette;
use cpui::{Color, IconName, Motion, MotionEffect, Response, Ui};

const SELECTION_SECONDS: f32 = 0.12;

/// 仅在前台窗口播放视觉反馈。
pub(crate) fn feedback_motion(ui: &Ui<'_>) -> bool {
    ui.window_focused() && ui.theme().motion_enabled(MotionEffect::Feedback)
}

/// 在调用方稳定的组件键内过渡选中强度。
pub(crate) fn selection_progress(ui: &mut Ui<'_>, active: bool) -> f32 {
    let seconds = if feedback_motion(ui) { SELECTION_SECONDS } else { 0.0 };
    ui.animate_with("selection", if active { 1.0 } else { 0.0 }, Motion::new(seconds))
}

/// 按选中强度叠加主题强调色。
pub(crate) fn selection_fill(color: Color, progress: f32) -> Color {
    color.alpha(color.a * progress)
}

/// 绘制不改变布局与热区的短色条。
pub(crate) fn navigation_mark(ui: &mut Ui<'_>, top: f32, progress: f32, palette: &UiPalette) {
    if progress > 0.0 {
        ui.row().absolute().left(2).top(top).size(2, 12).rounded(1)
            .bg(selection_fill(palette.accent_text, progress)).children(|_| {});
    }
}

/// 根据选中强度过渡标签底色。
pub(crate) fn tab_fill(inactive_pane_selection: bool, progress: f32, palette: &UiPalette) -> Color {
    let base = if inactive_pane_selection { palette.surface_2 } else { palette.tabbar_bg };
    base.mix(palette.tabbar_bg.mix(palette.accent_text, 0.13), progress)
}

/// 在当前标签下沿绘制短强调线。
pub(crate) fn tab_mark(ui: &mut Ui<'_>, progress: f32, palette: &UiPalette) {
    if progress > 0.0 {
        ui.row().absolute().left(8).bottom(1).size(18, 2).rounded(1)
            .bg(selection_fill(palette.accent_text, progress)).children(|_| {});
    }
}

/// 为左右工具轨提供一致的交互与键盘响应。
pub(crate) fn rail_button(
    ui: &mut Ui<'_>, key: &'static str, label: &str, icon: IconName, tip: &str, active: bool,
    palette: &UiPalette,
) -> Response {
    ui.key(("rail-button", key), |ui| {
        let progress = selection_progress(ui, active);
        let selected = selection_fill(palette.accent_soft, progress);
        let base = if icon == IconName::Plus { palette.card_bg.mix(palette.accent_text, 0.12 * progress) } else { selected };
        let hover = palette.surface_2.mix(palette.accent_text, 0.06 + 0.06 * progress);
        let pressed = palette.surface_2.mix(palette.accent_text, 0.16);
        ui.row().size(30, 30).center().rounded(7).bg(base)
            .hover(|s| s.bg(hover)).active(|s| s.bg(pressed)).children(|ui| {
                let response = ui.button(label).icon(icon).icon_only().ghost().small().tooltip(tip).response();
                navigation_mark(ui, 9.0, progress, palette);
                response
            })
    })
}

#[cfg(test)]
#[path = "selection_motion_tests.rs"]
mod tests;
