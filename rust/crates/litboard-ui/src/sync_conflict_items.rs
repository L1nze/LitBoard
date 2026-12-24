//! 绘制云同步差异与本机、云端及跳过选择。

use super::*;
use crate::settings_actions::SyncConflictItemView;

/// 渲染字段级冲突逐项对照卡片列表。
pub(super) fn render_conflict_items(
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
        ui.text(palette.t("当前无可显示的冲突项，可直接应用同步。", "No conflicts to display. You can apply the sync.")).text_sm().muted();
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
    let diffs = meta.filter(|m| !m.diff_fields.is_empty())
        .map(|m| m.diff_fields.join(palette.t("、", ", "))).unwrap_or_else(|| item.field.clone());
    let reset = item.conflict_id == "__litboard_local_empty_reset__";
    let (collection, title, field) = if reset && palette.language == crate::UiLanguage::EnUs {
        ("Library protection", "Possible empty library reset", "Whole-library confirmation")
    } else { (item.collection.as_str(), title, diffs.as_str()) };
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.column().w_fill().gap(1).children(|ui| {
                ui.text(format_args!("[{collection}] {title}")).text_sm().font_semibold().truncate();
                ui.text(format_args!("{} {field}", palette.t("差异字段：", "Changed fields:"))).text_sm().muted().truncate();
            });
            render_three_way_choice_buttons(ui, item, skipped, palette, actions);
        });
        let dates = meta.map_or(("—", "—"), |m| (m.local_updated_at.as_str(), m.remote_updated_at.as_str()));
        render_comparison(ui, item, dates, reset, palette);
    });
}

/// 对照两端原文，整库保护显示操作影响。
fn render_comparison(ui: &mut Ui<'_>, item: &SyncConflictItemView, dates: (&str, &str), reset: bool, palette: &UiPalette) {
    let (local, remote) = if reset && palette.language == crate::UiLanguage::EnUs {
        (
            "Remove baseline records missing locally and unchanged in the cloud. Other records follow the reviewed sync choices.",
            "Keep cloud records. When neither side has papers, recover missing records from the last sync baseline.",
        )
    } else { (item.local_preview.as_str(), item.remote_preview.as_str()) };
    ui.row().w_fill().gap(8).children(|ui| {
        for (heading, date, text) in [
            (palette.t("本机版本 · 更新：", "Local version · updated:"), dates.0, local),
            (palette.t("云端版本 · 更新：", "Cloud version · updated:"), dates.1, remote),
        ] {
            ui.column().w_fill().p(6).gap(2).rounded(6).bg(palette.surface_2).children(|ui| {
                ui.text(format_args!("{heading} {date}")).text_sm().muted();
                ui.text(text).text_sm().mono();
            });
        }
    });
}

/// 渲染冲突和整库保护的独立选择按钮。
fn render_three_way_choice_buttons(
    ui: &mut Ui<'_>,
    item: &SyncConflictItemView,
    skipped: bool,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let loc_on = !skipped && item.choice_local == Some(true);
    let rem_on = !skipped && item.choice_local == Some(false);
    let reset = item.conflict_id == "__litboard_local_empty_reset__";
    let local_label = if reset { palette.t("确认移除旧记录", "Confirm removal of old records") } else { palette.t("保留本机", "Keep local") };
    let remote_label = if reset { palette.t("恢复记录", "Recover records") } else { palette.t("采用云端", "Use cloud") };
    if (if loc_on { ui.button(local_label).primary().small() } else { ui.button(local_label).outline().small() }).clicked() {
        actions.push(UiAction::Settings(SettingsAction::SetConflictChoice { conflict_id: item.conflict_id.clone(), use_local: true }));
    }
    if (if rem_on { ui.button(remote_label).primary().small() } else { ui.button(remote_label).outline().small() }).clicked() {
        actions.push(UiAction::Settings(SettingsAction::SetConflictChoice { conflict_id: item.conflict_id.clone(), use_local: false }));
    }
    if !reset && (if skipped { ui.button(palette.t("跳过", "Skip")).primary().small() } else { ui.button(palette.t("跳过", "Skip")).outline().small() }).clicked() {
        actions.push(UiAction::Settings(SettingsAction::SetConflictSkip { conflict_id: item.conflict_id.clone() }));
    }
}
