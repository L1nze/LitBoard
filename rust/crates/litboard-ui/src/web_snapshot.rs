//! 只读网页快照预览，所有内容均作为普通文本显示。
use crate::dialogs::sync_dialog_flag;
use crate::{UiPalette, UiViewState};
use cpui::Ui;

/// 使用原生文字控件分页显示离线正文。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let preview = &mut state.reader_workbench.snapshot_preview;
    ui.key("overlay-web-snapshot", |ui| {
        sync_dialog_flag(ui, "web-snapshot", preview.is_some());
        let Some((name, pages, index)) = preview else { return };
        ui.dialog("web-snapshot").title(palette.t("网页快照 · 只读", "Web snapshot · Read only")).children(|ui| {
            ui.text(name.as_str()).font_semibold().w_fill().truncate();
            ui.scroll().w_fill().max_h(420).children(|ui| {
                ui.text(&pages[*index]).w_fill().selectable();
            });
            if pages.len() > 1 {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    if ui.button(palette.t("上一页", "Previous")).disabled(*index == 0).clicked() { *index -= 1; }
                    ui.text(format!("{} / {}", *index + 1, pages.len()));
                    if ui.button(palette.t("下一页", "Next")).disabled(*index + 1 == pages.len()).clicked() { *index += 1; }
                });
            }
        });
        if ui.dialog_dismissed("web-snapshot") { *preview = None; }
    });
}
