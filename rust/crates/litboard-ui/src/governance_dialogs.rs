//! 治理弹窗（上）：批量编辑、库内查重合并、作者变体合并与标签管理。
//! 所有弹窗均置于独立 `ui.key("overlay-...", ...)` 中隔离 Overlay ID，避免淡出漂移。

use crate::dialogs::sync_dialog_flag;
use crate::governance_bars::render_tag_manager_dialog;
use crate::governance_types::{AuthorGroupView, DedupeGroupView, GovAction};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, IconName, Ui};

/// 渲染批量编辑、库内查重、作者合并与标签管理四项治理弹窗。
pub(crate) fn render_governance_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_bulk_edit_dialog(ui, state, actions);
    render_dedupe_dialog(ui, state, palette, actions);
    render_author_merge_dialog(ui, state, palette, actions);
    render_tag_manager_dialog(ui, state, palette, actions);
}

/// 渲染多选文献批量字段编辑弹窗（状态/年份/期刊/评分/增删标签）。
fn render_bulk_edit_dialog(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-bulk-edit", |ui| {
        sync_dialog_flag(ui, "bulk-edit", state.gov.bulk_edit_open);
        let n = state.gov.checked_ids.len();
        ui.dialog("bulk-edit").title(format!("批量编辑已选 {n} 篇文献")).children(|ui| {
            ui.column().w(460).gap(9).children(|ui| {
                render_bulk_status_and_rating(ui, state);
                render_bulk_meta_fields(ui, state);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button("取消").ghost().small().clicked() {
                        ui.close_dialog("bulk-edit");
                        state.gov.bulk_edit_open = false;
                    }
                    if ui.button("应用批量修改").icon(IconName::Check).primary().small().disabled(n == 0).clicked() {
                        let draft = std::mem::take(&mut state.gov.bulk_edit);
                        actions.push(UiAction::Governance(GovAction::ApplyBulkEdit(draft)));
                        ui.close_dialog("bulk-edit");
                        state.gov.bulk_edit_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("bulk-edit") {
            state.gov.bulk_edit_open = false;
        }
    });
}

/// 渲染批量编辑弹窗内的阅读状态与星级评分选择器。
fn render_bulk_status_and_rating(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text("阅读状态").text_sm().muted().w(62);
        for (val, label) in [("", "不修改"), ("unread", "未读"), ("reading", "在读")] {
            let active = state.gov.bulk_edit.status == val;
            let btn = if active { ui.button(label).primary().small() } else { ui.button(label).outline().small() };
            if btn.clicked() {
                state.gov.bulk_edit.status = val.to_owned();
            }
        }
    });
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text("星级评分").text_sm().muted().w(62);
        let keep = state.gov.bulk_edit.rating.is_none();
        if (if keep { ui.button("不修改").primary().small() } else { ui.button("不修改").outline().small() }).clicked() {
            state.gov.bulk_edit.rating = None;
        }
        for s in 0..=5u8 {
            let lbl = if s == 0 { "清零".to_owned() } else { format!("{s}★") };
            let active = state.gov.bulk_edit.rating == Some(s);
            if (if active { ui.button(&lbl).primary().small() } else { ui.button(&lbl).outline().small() }).clicked() {
                state.gov.bulk_edit.rating = Some(s);
            }
        }
    });
}

/// 渲染批量编辑弹窗内的年份、期刊与增删标签输入框。
fn render_bulk_meta_fields(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text("年份").text_sm().muted().w(62);
        ui.text_input(&mut state.gov.bulk_edit.year).placeholder("留空不修改").w(110).small();
        ui.checkbox(&mut state.gov.bulk_edit.clear_year, "清空年份");
    });
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text("期刊/会议").text_sm().muted().w(62);
        ui.text_input(&mut state.gov.bulk_edit.venue).placeholder("留空不修改").w_fill().small();
        ui.checkbox(&mut state.gov.bulk_edit.clear_venue, "清空");
    });
    ui.text_input(&mut state.gov.bulk_edit.add_tags).placeholder("批量新增标签（逗号分隔，如 Rust, AI）").w_fill().small();
    ui.text_input(&mut state.gov.bulk_edit.remove_tags).placeholder("批量移除标签（逗号分隔）").w_fill().small();
}

/// 渲染库内查重与无损合并弹窗（按 PDF 指纹 / DOI / 标题+年份分组）。
fn render_dedupe_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-dedupe", |ui| {
        sync_dialog_flag(ui, "dedupe-lib", state.gov.dedupe_open);
        ui.dialog("dedupe-lib").title("库内查重与合并").children(|ui| {
            let count = state.gov.dedupe_groups.len();
            ui.column().w(460).gap(10).children(|ui| {
                let summary = if count == 0 {
                    "未检测到疑似重复文献组（已扫描 PDF 指纹、DOI 与规范化标题+年份）。".to_owned()
                } else {
                    format!("发现 {count} 组疑似重复文献：选定保留主条目后，其余条目的标签、目录、笔记、批注与附件将无损合并。")
                };
                ui.text(summary).text_sm().muted();
                render_dedupe_group_list(ui, state, palette, actions);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button("重新扫描").icon(IconName::Refresh).outline().small().clicked() {
                        actions.push(UiAction::Governance(GovAction::OpenDedupe));
                    }
                    if count > 0 && ui.button("合并全部组").icon(IconName::GitMerge).primary().small().clicked() {
                        actions.push(UiAction::Governance(GovAction::MergeAllDedupe));
                    }
                    if ui.button("关闭").ghost().small().clicked() {
                        ui.close_dialog("dedupe-lib");
                        state.gov.dedupe_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("dedupe-lib") {
            state.gov.dedupe_open = false;
        }
    });
}

/// 渲染查重分组滚动卡片列表。
fn render_dedupe_group_list(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.scroll().w_fill().max_h(320).gap(8).children(|ui| {
        for group in &mut state.gov.dedupe_groups {
            render_single_dedupe_group(ui, group, palette, border, actions);
        }
    });
}

/// 渲染单个查重候选组卡片与保留主条目切换按钮。
fn render_single_dedupe_group(
    ui: &mut Ui<'_>,
    group: &mut DedupeGroupView,
    palette: &UiPalette,
    border: Color,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.row().px(6).py(1).rounded(999).bg(palette.amber_soft).children(|ui| {
                ui.text(&group.reason).text_sm().text_color(palette.amber_text).font_semibold();
            });
            ui.text(format_args!("共 {} 篇", group.items.len())).text_sm().muted();
            ui.spacer();
            if ui.button("合并此组").icon(IconName::GitMerge).primary().small().clicked() {
                let dup_ids = group.items.iter().filter(|i| i.id != group.keep_id).map(|i| i.id.clone()).collect();
                actions.push(UiAction::Governance(GovAction::MergeDedupeGroup {
                    keep_id: group.keep_id.clone(),
                    dup_ids,
                }));
            }
        });
        for item in &group.items {
            let kept = item.id == group.keep_id;
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                let lbl = if kept { "★ 保留主条目" } else { "设为主条目" };
                let btn = if kept { ui.button(lbl).primary().small() } else { ui.button(lbl).outline().small() };
                if btn.clicked() {
                    group.keep_id = item.id.clone();
                }
                ui.column().w_fill().gap(1).children(|ui| {
                    ui.text(&item.title).text_sm().font_semibold().truncate();
                    let yr = item.year.map(|y| y.to_string()).unwrap_or_else(|| "—".into());
                    let pdf = if item.has_pdf { "有PDF" } else { "无PDF" };
                    ui.text(format_args!("{} · {yr} · {pdf} · {}标签 · {}笔记 · 完整度{}", item.authors, item.tag_count, item.note_count, item.score)).text_sm().muted().truncate();
                });
            });
        }
    });
}

/// 渲染作者变体统计与规范名合并弹窗。
fn render_author_merge_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-author-merge", |ui| {
        sync_dialog_flag(ui, "author-merge", state.gov.author_merge_open);
        ui.dialog("author-merge").title("作者变体合并").children(|ui| {
            let border = ui.theme().border;
            ui.column().w(460).gap(10).children(|ui| {
                let hint = if state.gov.author_groups.is_empty() {
                    "未检测到大小写、姓名顺序或缩写差异的作者变体。".to_owned()
                } else {
                    format!("检测到 {} 组作者变体：勾选待合并写法并确认规范作者名，批量写回相关文献。", state.gov.author_groups.len())
                };
                ui.text(hint).text_sm().muted();
                ui.scroll().w_fill().max_h(310).gap(8).children(|ui| {
                    for group in &mut state.gov.author_groups {
                        render_author_group_card(ui, group, palette, border, actions);
                    }
                });
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button("关闭").primary().small().clicked() {
                        ui.close_dialog("author-merge");
                        state.gov.author_merge_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("author-merge") {
            state.gov.author_merge_open = false;
        }
    });
}

/// 渲染单个作者变体分组卡片。
fn render_author_group_card(
    ui: &mut Ui<'_>,
    group: &mut AuthorGroupView,
    palette: &UiPalette,
    border: Color,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text("规范名").text_sm().muted();
            ui.text_input(&mut group.canonical).w_fill().small();
            let chosen: Vec<String> = group.variants.iter().filter(|v| v.selected).map(|v| v.name.clone()).collect();
            if ui.button("合并此组").icon(IconName::Users).primary().small().disabled(chosen.is_empty()).clicked() {
                actions.push(UiAction::Governance(GovAction::MergeAuthors {
                    variants: chosen,
                    canonical: group.canonical.trim().to_owned(),
                }));
            }
        });
        ui.flow().w_fill().gap(8).children(|ui| {
            for v in &mut group.variants {
                ui.checkbox(&mut v.selected, format!("{} ({})", v.name, v.count));
            }
        });
    });
}
