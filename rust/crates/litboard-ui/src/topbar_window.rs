//! 绘制标题栏右端的窗口控制按钮。

use crate::theme::UiPalette;
use crate::workspace_layout::RAIL_WIDTH;
use cpui::{Color, CursorIcon, Painter, Ui};

/// 渲染最小化、最大化和关闭按钮。
pub(super) fn render(ui: &mut Ui<'_>, palette: &UiPalette) {
    let (fg, hover_bg, maximized) = (palette.text_secondary, palette.surface_2, ui.window_maximized());
    ui.row().h(38).items_center().children(|ui| {
        if control(ui, hover_bg, fg, palette.t("最小化", "Minimize"), |p, c| p.line((1.0, 5.5), (10.0, 5.5), 1.1, c)) {
            ui.minimize_window();
        }
        let max_tip = if maximized { palette.t("还原窗口", "Restore window") } else { palette.t("最大化", "Maximize") };
        if control(ui, hover_bg, fg, max_tip, |p, c| {
            p.line((1.5, 1.5), (9.5, 1.5), 1.1, c); p.line((9.5, 1.5), (9.5, 9.5), 1.1, c);
            p.line((9.5, 9.5), (1.5, 9.5), 1.1, c); p.line((1.5, 9.5), (1.5, 1.5), 1.1, c);
        }) { ui.set_window_maximized(!maximized); }
        if control(ui, palette.danger_soft, fg, palette.t("关闭", "Close"), |p, c| {
            p.line((1.5, 1.5), (9.5, 9.5), 1.1, c); p.line((9.5, 1.5), (1.5, 9.5), 1.1, c);
        }) { ui.request_close(); }
    });
}

/// 绘制带指针反馈的窗口控制按钮。
fn control(ui: &mut Ui<'_>, hover_bg: Color, fg: Color, tip: &str, draw: impl FnOnce(&mut Painter<'_>, Color)) -> bool {
    let (_, resp) = ui.row().w(RAIL_WIDTH).h(38).center().hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| { ui.canvas(11, 11).pointer_events_none().paint(|p| draw(p, fg)); });
    ui.tooltip(&resp, tip);
    if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    resp.clicked()
}
