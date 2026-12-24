//! 展示同步冲突报告和导出入口。

use super::*;
use crate::settings_actions::SyncConflictItemView;

/// 渲染「同步冲突报告」弹窗（展示被覆盖本地条目并支持导出 JSON）。
pub(super) fn render_conflict_report_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-sync-conflict-report", |ui| {
        sync_dialog_flag(ui, "sync-conflict-report", state.sync_dialogs.conflict_report_open);
        ui.dialog("sync-conflict-report").title(palette.t("同步冲突报告", "Sync conflict report")).children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                ui.text(palette.t("以下条目在两台设备上均有改动，可导出冲突对照 JSON 留底。", "These items changed on both devices. Export the conflict report as JSON to keep a copy.")).text_sm().muted();
                render_report_items(ui, &state.sync_dialogs.report_items, palette);
                inline_status(ui, &state.sync_dialogs.report_status, palette);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(palette.t("导出被覆盖版本 JSON", "Export overwritten versions (JSON)")).icon(IconName::Copy).outline().small().clicked() {
                        actions.push(UiAction::Settings(SettingsAction::ExportConflictsJson));
                    }
                    if ui.button(palette.t("知道了", "OK")).primary().small().clicked() {
                        ui.close_dialog("sync-conflict-report");
                        state.sync_dialogs.conflict_report_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("sync-conflict-report") {
            state.sync_dialogs.conflict_report_open = false;
        }
    });
}

/// 显示被覆盖条目的本机和云端值。
fn render_report_items(ui: &mut Ui<'_>, items: &[SyncConflictItemView], palette: &UiPalette) {
    ui.scroll().w_fill().max_h(340).children(|ui| {
        ui.column().w_fill().gap(6).children(|ui| {
            for item in items {
                ui.column().w_fill().p(8).gap(4).rounded(6).bg(palette.surface_2).children(|ui| {
                    ui.text(format_args!("{} · {}", item.entity_id, item.field)).text_sm().font_semibold();
                    ui.text(format_args!("{} {}", palette.t("本机：", "Local:"), item.local_preview)).text_sm().mono();
                    ui.text(format_args!("{} {}", palette.t("云端：", "Cloud:"), item.remote_preview)).text_sm().mono();
                });
            }
        });
    });
}
