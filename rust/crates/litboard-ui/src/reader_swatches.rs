//! 为划词浮层和阅读器侧栏提供键鼠可操作的批注色点。

use crate::UiPalette;
use cpui::{Color, CursorIcon, Key, Painter, Rect, Ui, accesskit::Role};

/// 保持各入口原有绿色值并互认当前选择。
pub(crate) fn render(ui: &mut Ui<'_>, selected: &mut u32, p: &UiPalette, green: u32) {
    let swatches = [
        (0xffd400, p.t("黄色高亮", "Yellow highlight")),
        (green, p.t("绿色高亮", "Green highlight")),
        (0x60a5fa, p.t("蓝色高亮", "Blue highlight")),
        (0xf472b6, p.t("粉色高亮", "Pink highlight")),
        (0xc084fc, p.t("紫色高亮", "Purple highlight")),
    ];
    ui.row().gap(2).items_center().children(|ui| {
        for (hex, label) in swatches {
            let active = *selected == hex || hex == green && matches!(*selected, 0x34d399 | 0x4ade80);
            if ui.key(hex, |ui| color_button(ui, hex, label, active, p)) { *selected = hex; }
        }
    });
}

/// 使用鼠标、空格或回车选择一种颜色。
fn color_button(ui: &mut Ui<'_>, hex: u32, label: &str, active: bool, p: &UiPalette) -> bool {
    let response = ui.canvas(21, 21).rounded(5).keys(&[Key::Space, Key::Enter])
        .aria_role(Role::Button).aria_label(label)
        .aria_description(if active { p.t("已选中", "Selected") } else { "" })
        .paint(|painter| paint_swatch(painter, hex, active, p));
    ui.tooltip(&response, label);
    if response.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    response.clicked() || ui.key_pressed_on(&response, Key::Space) || ui.key_pressed_on(&response, Key::Enter)
}

/// 用高对比对勾和描边标出当前颜色。
fn paint_swatch(painter: &mut Painter<'_>, hex: u32, active: bool, p: &UiPalette) {
    let response = painter.response();
    if response.hovered() || response.pressed() {
        painter.rounded(Rect::new(0.0, 0.0, 21.0, 21.0), 5.0, p.surface_2);
    }
    if active {
        painter.rounded(Rect::new(2.0, 2.0, 17.0, 17.0), 8.5, p.accent_text);
        painter.rounded(Rect::new(3.0, 3.0, 15.0, 15.0), 7.5, p.card_bg);
    }
    painter.rounded(Rect::new(4.0, 4.0, 13.0, 13.0), 6.5, Color::hex(hex));
    if active {
        let ink = Color::hex(0x18251f);
        painter.line((7.0, 10.5), (9.5, 13.0), 1.4, ink);
        painter.line((9.5, 13.0), (14.0, 8.5), 1.4, ink);
    }
}
