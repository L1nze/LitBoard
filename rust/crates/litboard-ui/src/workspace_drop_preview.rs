//! 在目标窗格内部绘制不拦截拖放的分栏预览。

use super::{DIVIDER, strip::{self, TabDropHint}};
use crate::workspace_tabs::Pane;
use crate::{TabDrop, UiAction, UiPalette, UiViewState};
use cpui::{Color, Rect, Response, Ui};

/// 用实际落点选择预览或执行标签移动。
pub(super) fn render(
    ui: &mut Ui<'_>, body: &Response, bounds: Rect, pane: &Pane, state: &UiViewState,
    palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let zone = |x, y| body_zone(x, y, pane.tabs.len());
    let drop = match strip::tab_drop(ui, body, pane.id, state, zone, actions) {
        Some(TabDropHint::Allowed(drop)) => drop,
        Some(TabDropHint::OnlyTab) => return show_only_tab_notice(ui, palette),
        None => return,
    };
    let preview = preview_rect(bounds.w, bounds.h, drop).inset(2.0, 2.0);
    if preview.w <= 6.0 || preview.h <= 6.0 { return; }
    paint_preview(ui, (bounds.w, bounds.h), preview, palette.accent_text);
}

/// 提示同窗仅有一个标签时无法分栏。
fn show_only_tab_notice(ui: &mut Ui<'_>, palette: &UiPalette) {
    ui.row().self_center().justify_self_center().px(12).py(6).rounded(6)
        .bg(palette.amber_soft).border(1, palette.amber_text).children(|ui| {
            ui.text(palette.t("只有一个标签，无法分栏", "One tab cannot split this pane"))
                .text_sm().text_color(palette.amber_text);
        });
}

/// 从最近的边缘选择分栏方向。
fn body_zone(x: f32, y: f32, end: usize) -> TabDrop {
    [(x, TabDrop::Left), (1.0 - x, TabDrop::Right), (y, TabDrop::Top), (1.0 - y, TabDrop::Bottom)]
        .into_iter().filter(|(distance, _)| *distance < 0.24)
        .min_by(|a, b| a.0.total_cmp(&b.0)).map_or(TabDrop::Insert(end), |(_, drop)| drop)
}

/// 按窗格和实际分隔柄尺寸计算半幅落点。
fn preview_rect(width: f32, height: f32, drop: TabDrop) -> Rect {
    let half_width = (width - DIVIDER).max(0.0) / 2.0;
    let half_height = (height - DIVIDER).max(0.0) / 2.0;
    match drop {
        TabDrop::Left => Rect::new(0.0, 0.0, half_width, height),
        TabDrop::Right => Rect::new(width - half_width, 0.0, half_width, height),
        TabDrop::Top => Rect::new(0.0, 0.0, width, half_height),
        TabDrop::Bottom => Rect::new(0.0, height - half_height, width, half_height),
        TabDrop::Insert(_) => Rect::new(width * 0.18, height * 0.18, width * 0.64, height * 0.64),
    }
}

/// 绘制主题色半透明填充和清晰边框。
fn paint_preview(ui: &mut Ui<'_>, (width, height): (f32, f32), rect: Rect, accent: Color) {
    ui.canvas(width, height).pointer_events_none().paint(|painter| {
        painter.rect(rect, accent.alpha(0.23));
        let Rect { x, y, w, h } = rect;
        let stroke = 3.0;
        for edge in [
            Rect::new(x, y, w, stroke),
            Rect::new(x, y + h - stroke, w, stroke),
            Rect::new(x, y, stroke, h),
            Rect::new(x + w - stroke, y, stroke, h),
        ] {
            painter.rect(edge, accent);
        }
    });
}
