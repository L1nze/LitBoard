//! 绘制标题栏右端的窗口控制按钮。

use crate::theme::UiPalette;
use crate::workspace_layout::RAIL_WIDTH;
use cpui::{Color, CursorIcon, Painter, Ui};

/// 渲染最小化、最大化和关闭按钮。
pub(super) fn render(ui: &mut Ui<'_>, palette: &UiPalette) {
    let (fg, hover_bg, maximized) = (palette.text_secondary, palette.surface_2, ui.window_maximized());
    let close_fg = ui.theme().foreground;
    ui.row().h(38).items_center().children(|ui| {
        if control(ui, hover_bg, fg, palette.t("最小化", "Minimize"), |p, c| p.line((1.0, 5.5), (10.0, 5.5), 1.1, c)) {
            ui.minimize_window();
        }
        let max_tip = if maximized { palette.t("还原窗口", "Restore window") } else { palette.t("最大化", "Maximize") };
        if control(ui, hover_bg, fg, max_tip, |p, c| draw_maximize(p, c, maximized)) {
            ui.set_window_maximized(!maximized);
        }
        if control(ui, palette.danger_soft, close_fg, palette.t("关闭", "Close"), |p, c| {
            p.line((1.5, 1.5), (9.5, 9.5), 1.25, c);
            p.line((9.5, 1.5), (1.5, 9.5), 1.25, c);
        }) { ui.request_close(); }
    });
}

/// 用单窗口或叠放窗口区分当前操作。
fn draw_maximize(p: &mut Painter<'_>, color: Color, maximized: bool) {
    let (left, top, right, bottom) = if maximized {
        p.line((4.0, 1.0), (10.0, 1.0), 1.1, color);
        p.line((10.0, 1.0), (10.0, 7.0), 1.1, color);
        (1.0, 3.5, 7.5, 10.0)
    } else { (1.5, 1.5, 9.5, 9.5) };
    p.line((left, top), (right, top), 1.1, color);
    p.line((right, top), (right, bottom), 1.1, color);
    p.line((right, bottom), (left, bottom), 1.1, color);
    p.line((left, bottom), (left, top), 1.1, color);
}

/// 绘制带指针反馈的窗口控制按钮。
fn control(ui: &mut Ui<'_>, hover_bg: Color, fg: Color, tip: &str, draw: impl FnOnce(&mut Painter<'_>, Color)) -> bool {
    let (_, resp) = ui.row().w(RAIL_WIDTH).h(38).center().hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| { ui.canvas(11, 11).pointer_events_none().paint(|p| draw(p, fg)); });
    ui.tooltip(&resp, tip);
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemePreset, litboard_light_theme};
    use cpui::{App, Context, Offscreen};

    struct Controls;

    impl App for Controls {
        /// 构造单独的窗控区域供离屏核验。
        fn ui(&mut self, ui: &mut Ui<'_>) {
            render(ui, &UiPalette::for_preset(ThemePreset::EverforestLight));
        }
    }

    /// 最大化前后只更换中间窗口按钮的图形。
    #[test]
    fn maximize_and_restore_use_distinct_glyphs() {
        let mut ctx = Context::new(litboard_light_theme());
        let mut target = Offscreen::new(126.0, 38.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut Controls);
        ctx.frame(&mut target, &mut Controls);
        let before = target.snapshot().pixels.to_vec();
        ctx.set_window_maximized(true);
        ctx.frame(&mut target, &mut Controls);
        let after = target.snapshot();
        let changed: Vec<_> = before.iter().zip(after.pixels.iter()).enumerate()
            .filter_map(|(index, (a, b))| (a != b).then_some(index % 126)).collect();
        assert!(!changed.is_empty() && changed.iter().all(|x| (42..84).contains(x)), "{changed:?}");
    }
}
