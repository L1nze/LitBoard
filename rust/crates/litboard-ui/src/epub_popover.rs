//! 电子书选区、批注颜色与摘录操作。

use super::{EPUB_HIGHLIGHT_COLORS, EpubAction, EpubReaderViewState, UiPalette};
use cpui::{IconName, Ui};

/// 显示选区控件并报告评论焦点。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) -> bool {
    let border = ui.theme().accent;
    let (_, _, _, card_bg) = state.prefs.theme.colors();
    let mut typing = false;
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(card_bg).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.icon(IconName::Highlight).size(13).text_color(palette.accent_text);
            ui.text(palette.t("选区批注", "Annotate selection")).text_sm().font_semibold().text_color(palette.accent_text);
            ui.spacer();
            let close = palette.t("关闭批注浮条", "Close annotation");
            if ui.button(close).icon(IconName::Close).icon_only().ghost().small().tooltip(close).clicked() {
                actions.push(EpubAction::DismissPopover);
            }
        });
        ui.text(&state.selected_text).text_sm().truncate();
        ui.row().w_fill().flex_wrap().gap(6).items_center().children(|ui| {
            render_colors(ui, state, palette);
        });
        let input = ui.text_input(&mut state.popover_comment).placeholder(palette.t("可选批注评论…", "Optional comment…")).w_fill().small().response();
        typing = input.focused() || input.lost_focus();
        render_save_buttons(ui, state, palette, actions);
    });
    typing
}

/// 切换选区批注颜色。
fn render_colors(ui: &mut Ui<'_>, state: &mut EpubReaderViewState, palette: &UiPalette) {
    for ((hex, name), en) in EPUB_HIGHLIGHT_COLORS.into_iter().zip(["Yellow", "Green", "Blue", "Pink", "Purple"]) {
        let button = ui.button(palette.t(name, en)).small();
        let button = if state.popover_color_hex == hex { button.primary() } else { button.outline() };
        if button.clicked() { state.popover_color_hex = hex; }
    }
}

/// 保存批注或将选中文字加入笔记。
fn render_save_buttons(ui: &mut Ui<'_>, state: &EpubReaderViewState, palette: &UiPalette, actions: &mut Vec<EpubAction>) {
    ui.row().w_fill().gap(6).flex_wrap().children(|ui| {
        for (kind, label) in [("highlight", palette.t("高亮", "Highlight")), ("underline", palette.t("下划线", "Underline")), ("note", palette.t("笔记", "Note"))] {
            let btn = if kind == "highlight" { ui.button(label).primary().small() } else { ui.button(label).outline().small() };
            if btn.clicked() {
                actions.push(EpubAction::SaveAnnotation {
                    kind: kind.into(), color_hex: state.popover_color_hex, text: state.selected_text.clone(),
                    comment: state.popover_comment.clone(), cfi: state.selected_cfi.clone(),
                });
            }
        }
        if ui.button(palette.t("摘录入笔记", "Add excerpt to note")).outline().small().clicked() {
            actions.push(EpubAction::SelectionToNote);
        }
    });
}
