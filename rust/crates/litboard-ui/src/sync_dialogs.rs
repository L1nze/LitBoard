//! 远端同步对照弹窗（冲突逐项/批量决议、整理云端二次确认）与同步冲突报告弹窗。

use crate::dialogs::sync_dialog_flag;
use crate::settings_dialog::inline_status;
use crate::settings_actions::{SettingsAction, SyncDialogMode};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};
#[path = "sync_conflict_items.rs"]
mod conflict_items;
#[path = "sync_conflict_report.rs"]
mod conflict_report;
use conflict_items::render_conflict_items;
use conflict_report::render_conflict_report_dialog;

/// 渲染远端同步对照弹窗与同步冲突报告弹窗（均以独立 `ui.key` 隔离）。
pub(crate) fn render_sync_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_remote_plan_dialog(ui, state, palette, actions);
    render_conflict_report_dialog(ui, state, palette, actions);
}

/// 渲染「云端同步对照 / 恢复 / 以本机为准整理云端」弹窗。
fn render_remote_plan_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-sync-remote-plan", |ui| {
        sync_dialog_flag(ui, "sync-remote-plan", state.sync_dialogs.remote_plan_open);
        let title = plan_title(&state.sync_dialogs, palette);
        ui.dialog("sync-remote-plan")
            .title(title)
            .children(|ui| render_remote_plan_body(ui, state, palette, actions));
        if ui.dialog_dismissed("sync-remote-plan") {
            state.sync_dialogs.remote_plan_open = false;
        }
    });
}

/// 根据同步模式显示适用的标题。
fn plan_title<'a>(state: &'a crate::SyncDialogsState, palette: &UiPalette) -> &'a str {
    if palette.language == crate::UiLanguage::ZhCn && !state.title.is_empty() { return &state.title; }
    match state.mode {
        SyncDialogMode::Merge => palette.t("云端同步对照", "Compare local and cloud libraries"),
        SyncDialogMode::Restore => palette.t("从云端恢复对照", "Review cloud restore"),
        SyncDialogMode::Mirror => palette.t("以本机为准整理云端", "Mirror local library to cloud"),
    }
}

/// 渲染远端同步对照弹窗主体：工具栏、Mirror 确认项、冲突列表与底部操作。
fn render_remote_plan_body(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(10).children(|ui| {
        let summary = if palette.language == crate::UiLanguage::EnUs && !state.sync_dialogs.summary_en.is_empty() {
            &state.sync_dialogs.summary_en
        } else { &state.sync_dialogs.summary };
        ui.text(summary).text_sm().muted();
        if state.sync_dialogs.mode == SyncDialogMode::Mirror {
            render_mirror_confirm_box(ui, state, palette);
        } else {
            render_plan_toolbar(ui, state, palette, actions);
        }
        render_bulk_delete_box(ui, state, palette);
        ui.scroll().w_fill().max_h(360).children(|ui| {
            ui.column().w_fill().gap(8).pr(6).children(|ui| {
                if state.sync_dialogs.mode == SyncDialogMode::Mirror {
                    render_mirror_items(ui, state, palette);
                } else {
                    render_conflict_items(ui, state, palette, actions);
                }
            });
        });
        inline_status(ui, &state.sync_dialogs.plan_status, palette);
        render_plan_footer(ui, state, palette, actions);
    });
}

/// 渲染批量决议（全部本机 / 全部云端）与搜索过滤工具栏。
fn render_plan_toolbar(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        let reset = state.sync_dialogs.conflicts.iter().any(|c| c.conflict_id == "__litboard_local_empty_reset__");
        if !reset && ui.button(palette.t("全部本机", "Keep all local")).outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::SetAllConflicts { use_local: true }));
        }
        if !reset && ui.button(palette.t("全部云端", "Use all cloud")).outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::SetAllConflicts { use_local: false }));
        }
        let decided = state.sync_dialogs.conflicts.iter().filter(|c| c.choice_local.is_some()).count();
        let skipped = state.sync_dialogs.skipped_ids.len();
        let total = state.sync_dialogs.conflicts.len();
        let counts = if palette.language == crate::UiLanguage::EnUs { format!("Resolved {decided}/{total} · Skipped {skipped}") }
            else { format!("已决 {decided}/{total} · 跳过 {skipped}") };
        ui.text(counts).text_sm().muted();
        ui.spacer();
        ui.text_input(&mut state.sync_dialogs.filter).placeholder(palette.t("搜索标题/字段/内容…", "Search conflicts…")).w(200).small();
    });
}

/// 渲染「以本机为准整理云端」二次确认与可选归档多余文件复选框。
fn render_mirror_confirm_box(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(palette.amber_soft).children(|ui| {
        ui.text(palette.t("请先暂停其他设备的同步。整理会用本机内容更新云端，多余文件可移入云端备份目录，不会直接销毁。", "Pause sync on other devices first. This updates the cloud with local data. Extra files can be moved to the cloud backup folder."))
            .text_sm()
            .text_color(palette.amber_text);
        ui.checkbox(&mut state.sync_dialogs.mirror_confirm, palette.t("我已核对下方清单，确认以当前本机文献库为准", "I reviewed the list and confirm the local library is authoritative."));
        if !state.sync_dialogs.mirror_extras.is_empty() && state.sync_dialogs.mirror_cleanup_supported {
            ui.checkbox(&mut state.sync_dialogs.mirror_cleanup, palette.t("同时将清单中的多余文件移入云端备份目录", "Move listed extra files to the cloud backup folder."));
        }
    });
}

/// 渲染批量删除安全保护确认条。
fn render_bulk_delete_box(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let Some(warn) = state.sync_dialogs.bulk_delete_warning.clone() else { return };
    ui.column().w_fill().p(8).gap(4).rounded(8).bg(palette.danger_soft).children(|ui| {
        if palette.language == crate::UiLanguage::EnUs {
            ui.text("This sync needs confirmation. Check the account, destination, and changes before continuing.").text_sm().font_semibold();
            if let Some((removed, threshold)) = state.sync_dialogs.bulk_delete_counts {
                ui.text(format_args!("Bulk deletion guard: the cloud library will lose {removed} active papers (threshold: {threshold}).")).text_sm();
            }
        }
        ui.text(warn).text_sm().font_semibold();
        ui.checkbox(&mut state.sync_dialogs.allow_bulk_delete, palette.t("我已核对以上提示，确认执行本次同步", "I reviewed the warning and confirm this sync."));
    });
}

/// 渲染 Mirror 模式多余云端文件与缺失附件清单。
fn render_mirror_items(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let extras = state.sync_dialogs.mirror_extras.len();
    let missing = state.sync_dialogs.mirror_missing.len();
    let counts = if palette.language == crate::UiLanguage::EnUs { format!("Extra cloud attachments: {extras} · Missing attachments: {missing}") }
        else { format!("云端多余附件：{extras} 项 · 待补齐附件：{missing} 项") };
    ui.text(counts).text_sm().font_semibold();
    if state.sync_dialogs.mirror_extras.is_empty() && state.sync_dialogs.mirror_missing.is_empty() {
        ui.text(palette.t("云端附件清单与本机一致，无需移动多余文件。", "Cloud and local attachments match. No extra files to move.")).text_sm().muted();
        return;
    }
    for name in &state.sync_dialogs.mirror_extras {
        ui.row().w_fill().px(8).py(4).rounded(6).bg(palette.surface_2).children(|ui| {
            ui.text(palette.t("多余", "Extra")).text_sm().text_color(palette.amber_text);
            ui.text(name).text_sm().mono();
        });
    }
    for name in &state.sync_dialogs.mirror_missing {
        ui.row().w_fill().px(8).py(4).rounded(6).bg(palette.surface_2).children(|ui| {
            ui.text(palette.t("待补齐", "Missing")).text_sm().text_color(palette.accent_text);
            ui.text(name).text_sm().mono();
        });
    }
}

/// 渲染对照弹窗底部按钮（导出冲突 JSON、取消、应用选择并同步）。
fn render_plan_footer(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let blocked = match state.sync_dialogs.mode {
        SyncDialogMode::Mirror => !state.sync_dialogs.mirror_confirm,
        _ => {
            state.sync_dialogs.conflicts.iter().any(|c| c.choice_local.is_none() && !state.sync_dialogs.skipped_ids.contains(&c.conflict_id))
                || (state.sync_dialogs.bulk_delete_warning.is_some() && !state.sync_dialogs.allow_bulk_delete)
        }
    };
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if !state.sync_dialogs.conflicts.is_empty()
            && ui.button(palette.t("导出冲突 JSON", "Export conflicts (JSON)")).icon(IconName::Copy).outline().small().clicked()
        {
            actions.push(UiAction::Settings(SettingsAction::ExportConflictsJson));
        }
        ui.spacer();
        let close_label = if state.settings.sync_running { palette.t("后台继续", "Continue in background") } else { palette.t("关闭", "Close") };
        if ui.button(close_label).ghost().small().clicked() {
            ui.close_dialog("sync-remote-plan");
            state.sync_dialogs.remote_plan_open = false;
        }
        if ui.button(palette.t("应用选择并后台同步", "Apply and sync in background")).primary().small().disabled(blocked || state.settings.sync_running).clicked() {
            actions.push(UiAction::Settings(SettingsAction::ApplyRemotePlan));
        }
    });
}
