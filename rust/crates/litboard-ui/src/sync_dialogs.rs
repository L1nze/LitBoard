//! 远端同步对照弹窗（冲突逐项/批量决议、整理云端二次确认）与同步冲突报告弹窗。

use crate::dialogs::sync_dialog_flag;
use crate::settings_dialog::inline_status;
use crate::settings_actions::{SettingsAction, SyncConflictItemView, SyncDialogMode};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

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
        let title = if state.sync_dialogs.title.is_empty() {
            "云端同步对照".to_owned()
        } else {
            state.sync_dialogs.title.clone()
        };
        ui.dialog("sync-remote-plan")
            .title(title)
            .children(|ui| render_remote_plan_body(ui, state, palette, actions));
        if ui.dialog_dismissed("sync-remote-plan") {
            state.sync_dialogs.remote_plan_open = false;
        }
    });
}

/// 渲染远端同步对照弹窗主体：工具栏、Mirror 确认项、冲突列表与底部操作。
fn render_remote_plan_body(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(10).children(|ui| {
        ui.text(&state.sync_dialogs.summary).text_sm().muted();
        if state.sync_dialogs.mode == SyncDialogMode::Mirror {
            render_mirror_confirm_box(ui, state, palette);
        } else {
            render_plan_toolbar(ui, state, actions);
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
        render_plan_footer(ui, state, actions);
    });
}

/// 渲染批量决议（全部本机 / 全部云端）与搜索过滤工具栏。
fn render_plan_toolbar(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        if ui.button("全部本机").outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::SetAllConflicts { use_local: true }));
        }
        if ui.button("全部云端").outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::SetAllConflicts { use_local: false }));
        }
        let decided = state.sync_dialogs.conflicts.iter()
            .filter(|c| c.choice_local.is_some() || state.sync_dialogs.skipped_ids.contains(&c.conflict_id))
            .count();
        ui.text(format_args!("已决 {decided}/{}", state.sync_dialogs.conflicts.len())).text_sm().muted();
        ui.spacer();
        ui.text_input(&mut state.sync_dialogs.filter).placeholder("搜索标题/字段/内容…").w(200).small();
    });
}

/// 渲染「以本机为准整理云端」二次确认与可选归档多余文件复选框。
fn render_mirror_confirm_box(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(palette.amber_soft).children(|ui| {
        ui.text("请先暂停其他设备的同步。整理会用本机内容更新云端，多余文件可移入云端备份目录，不会直接销毁。")
            .text_sm()
            .text_color(palette.amber_text);
        ui.checkbox(&mut state.sync_dialogs.mirror_confirm, "我已核对下方清单，确认以当前本机文献库为准");
        if !state.sync_dialogs.mirror_extras.is_empty() && state.sync_dialogs.mirror_cleanup_supported {
            ui.checkbox(&mut state.sync_dialogs.mirror_cleanup, "同时将清单中的多余文件移入云端备份目录");
        }
    });
}

/// 渲染批量删除安全保护确认条。
fn render_bulk_delete_box(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let Some(warn) = state.sync_dialogs.bulk_delete_warning.clone() else { return };
    ui.column().w_fill().p(8).gap(4).rounded(8).bg(palette.danger_soft).children(|ui| {
        ui.text(warn).text_sm().font_semibold();
        ui.checkbox(&mut state.sync_dialogs.allow_bulk_delete, "我已确认允许本次批量删除变更");
    });
}

/// 渲染 Mirror 模式多余云端文件与缺失附件清单。
fn render_mirror_items(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    ui.text(format_args!("云端多余附件：{} 项 · 待补齐附件：{} 项", state.sync_dialogs.mirror_extras.len(), state.sync_dialogs.mirror_missing.len()))
        .text_sm()
        .font_semibold();
    if state.sync_dialogs.mirror_extras.is_empty() && state.sync_dialogs.mirror_missing.is_empty() {
        ui.text("云端附件清单与本机一致，无需移动多余文件。").text_sm().muted();
        return;
    }
    for name in &state.sync_dialogs.mirror_extras {
        ui.row().w_fill().px(8).py(4).rounded(6).bg(palette.surface_2).children(|ui| {
            ui.text("多余").text_sm().text_color(palette.amber_text);
            ui.text(name).text_sm().mono();
        });
    }
    for name in &state.sync_dialogs.mirror_missing {
        ui.row().w_fill().px(8).py(4).rounded(6).bg(palette.surface_2).children(|ui| {
            ui.text("待补齐").text_sm().text_color(palette.accent_text);
            ui.text(name).text_sm().mono();
        });
    }
}

/// 渲染字段级冲突逐项对照卡片列表。
fn render_conflict_items(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let needle = state.sync_dialogs.filter.trim().to_ascii_lowercase();
    let list: Vec<&SyncConflictItemView> = state.sync_dialogs.conflicts.iter().filter(|c| {
        let title = state.sync_dialogs.item_meta.get(&c.conflict_id).map(|m| m.title.as_str()).unwrap_or("");
        needle.is_empty()
            || title.to_ascii_lowercase().contains(&needle)
            || c.entity_id.to_ascii_lowercase().contains(&needle)
            || c.field.to_ascii_lowercase().contains(&needle)
            || c.local_preview.to_ascii_lowercase().contains(&needle)
            || c.remote_preview.to_ascii_lowercase().contains(&needle)
    }).collect();
    if list.is_empty() {
        ui.text("当前无可显示的冲突项，可直接应用同步。").text_sm().muted();
        return;
    }
    for item in list {
        render_single_conflict_card(ui, state, item, palette, actions);
    }
}

/// 渲染单条同步差异的标题、时间、差异字段与三态选择器（保留本机 / 采用云端 / 跳过）。
fn render_single_conflict_card(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    item: &SyncConflictItemView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let skipped = state.sync_dialogs.skipped_ids.contains(&item.conflict_id);
    let meta = state.sync_dialogs.item_meta.get(&item.conflict_id);
    let fallback_title = state.visible_papers.iter().find(|p| p.id.as_str() == item.entity_id).map(|p| p.title.as_str());
    let title = meta.map(|m| m.title.as_str()).filter(|s| !s.is_empty()).or(fallback_title).unwrap_or(&item.entity_id);
    let diffs = meta.filter(|m| !m.diff_fields.is_empty()).map(|m| m.diff_fields.join("、")).unwrap_or_else(|| item.field.clone());
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.column().w_fill().gap(1).children(|ui| {
                ui.text(format_args!("[{}] {title}", item.collection)).text_sm().font_semibold().truncate();
                ui.text(format_args!("差异字段：{diffs}")).text_sm().muted().truncate();
            });
            render_three_way_choice_buttons(ui, item, skipped, actions);
        });
        let (loc_ts, rem_ts) = meta.map_or(("—", "—"), |m| (m.local_updated_at.as_str(), m.remote_updated_at.as_str()));
        ui.row().w_fill().gap(8).children(|ui| {
            ui.column().w_fill().p(6).gap(2).rounded(6).bg(palette.surface_2).children(|ui| {
                ui.text(format_args!("本机版本 · 更新：{loc_ts}")).text_sm().muted();
                ui.text(&item.local_preview).text_sm().mono();
            });
            ui.column().w_fill().p(6).gap(2).rounded(6).bg(palette.surface_2).children(|ui| {
                ui.text(format_args!("云端版本 · 更新：{rem_ts}")).text_sm().muted();
                ui.text(&item.remote_preview).text_sm().mono();
            });
        });
    });
}

/// 渲染单条冲突的 3 态操作按钮组（保留本机 / 采用云端 / 跳过）。
fn render_three_way_choice_buttons(
    ui: &mut Ui<'_>,
    item: &SyncConflictItemView,
    skipped: bool,
    actions: &mut Vec<UiAction>,
) {
    let loc_on = !skipped && item.choice_local == Some(true);
    let rem_on = !skipped && item.choice_local == Some(false);
    if (if loc_on { ui.button("保留本机").primary().small() } else { ui.button("保留本机").outline().small() }).clicked() {
        actions.push(UiAction::Settings(SettingsAction::SetConflictChoice { conflict_id: item.conflict_id.clone(), use_local: true }));
    }
    if (if rem_on { ui.button("采用云端").primary().small() } else { ui.button("采用云端").outline().small() }).clicked() {
        actions.push(UiAction::Settings(SettingsAction::SetConflictChoice { conflict_id: item.conflict_id.clone(), use_local: false }));
    }
    if (if skipped { ui.button("跳过").primary().small() } else { ui.button("跳过").outline().small() }).clicked() {
        actions.push(UiAction::Settings(SettingsAction::SetConflictSkip { conflict_id: item.conflict_id.clone() }));
    }
}

/// 渲染对照弹窗底部按钮（导出冲突 JSON、取消、应用选择并同步）。
fn render_plan_footer(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let blocked = match state.sync_dialogs.mode {
        SyncDialogMode::Mirror => !state.sync_dialogs.mirror_confirm,
        _ => {
            state.sync_dialogs.conflicts.iter().any(|c| c.choice_local.is_none() && !state.sync_dialogs.skipped_ids.contains(&c.conflict_id))
                || (state.sync_dialogs.bulk_delete_warning.is_some() && !state.sync_dialogs.allow_bulk_delete)
        }
    };
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if !state.sync_dialogs.conflicts.is_empty()
            && ui.button("导出冲突 JSON").icon(IconName::Copy).outline().small().clicked()
        {
            actions.push(UiAction::Settings(SettingsAction::ExportConflictsJson));
        }
        ui.spacer();
        let close_label = if state.settings.sync_running { "后台继续" } else { "关闭" };
        if ui.button(close_label).ghost().small().clicked() {
            ui.close_dialog("sync-remote-plan");
            state.sync_dialogs.remote_plan_open = false;
        }
        if ui.button("应用选择并后台同步").primary().small().disabled(blocked || state.settings.sync_running).clicked() {
            actions.push(UiAction::Settings(SettingsAction::ApplyRemotePlan));
        }
    });
}

/// 渲染「同步冲突报告」弹窗（展示被覆盖本地条目并支持导出 JSON）。
fn render_conflict_report_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-sync-conflict-report", |ui| {
        sync_dialog_flag(ui, "sync-conflict-report", state.sync_dialogs.conflict_report_open);
        ui.dialog("sync-conflict-report").title("同步冲突报告").children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                ui.text("以下条目在两台设备上均有改动，可导出冲突对照 JSON 留底。").text_sm().muted();
                ui.scroll().w_fill().max_h(340).children(|ui| {
                    ui.column().w_fill().gap(6).children(|ui| {
                        for item in &state.sync_dialogs.report_items {
                            ui.column().w_fill().p(8).gap(4).rounded(6).bg(palette.surface_2).children(|ui| {
                                ui.text(format_args!("{} · {}", item.entity_id, item.field)).text_sm().font_semibold();
                                ui.text(format_args!("本机：{}", item.local_preview)).text_sm().mono();
                                ui.text(format_args!("云端：{}", item.remote_preview)).text_sm().mono();
                            });
                        }
                    });
                });
                inline_status(ui, &state.sync_dialogs.report_status, palette);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button("导出被覆盖版本 JSON").icon(IconName::Copy).outline().small().clicked() {
                        actions.push(UiAction::Settings(SettingsAction::ExportConflictsJson));
                    }
                    if ui.button("知道了").primary().small().clicked() {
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
