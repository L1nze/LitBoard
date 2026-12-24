//! 治理弹窗（上）：批量编辑、库内查重合并、作者变体合并与标签管理。
//! 所有弹窗均置于独立 `ui.key("overlay-...", ...)` 中隔离 Overlay ID，避免淡出漂移。

#[path = "governance_bulk_dialogs.rs"]
pub(crate) mod bulk;
#[path = "governance_attachment_dialogs.rs"]
mod attachments;
#[path = "folder_dialogs.rs"]
mod folder_dialogs;
#[path = "paper_delete_dialog.rs"]
mod paper_delete_dialog;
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
    bulk::render(ui, state, actions);
    attachments::render(ui, state, actions);
    render_dedupe_dialog(ui, state, palette, actions);
    render_author_merge_dialog(ui, state, palette, actions);
    render_tag_manager_dialog(ui, state, palette, actions);
    folder_dialogs::render_folder_dialogs(ui, state, actions);
    paper_delete_dialog::render_paper_delete(ui,state,actions);
}

/// 渲染库内查重与无损合并弹窗（按 PDF 指纹与 DOI 分组）。
fn render_dedupe_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-dedupe", |ui| {
        sync_dialog_flag(ui, "dedupe-lib", state.gov.dedupe_open);
        ui.dialog("dedupe-lib").title(palette.t("库内查重与合并", "Find and merge duplicates")).children(|ui| {
            let count = state.gov.dedupe_groups.len();
            ui.column().w(460).gap(10).children(|ui| {
                let summary = if count == 0 {
                    palette.t("未检测到疑似重复文献组（已扫描 PDF 指纹和 DOI）。", "No duplicates found by PDF fingerprint or DOI.").to_owned()
                } else if palette.language == crate::UiLanguage::EnUs {
                    format!("Found {count} possible duplicate groups. Choose a primary paper to keep. Tags, folders, notes, annotations and attachments from the other papers will be merged into it.")
                } else {
                    format!("发现 {count} 组疑似重复文献：选定保留主条目后，其余条目的标签、目录、笔记、批注与附件将无损合并。")
                };
                ui.text(summary).text_sm().muted();
                render_dedupe_group_list(ui, state, palette, actions);
                render_dedupe_footer(ui, state, palette, count, actions);
            });
        });
        if ui.dialog_dismissed("dedupe-lib") {
            state.gov.dedupe_open = false;
        }
    });
}

/// 查重对话框的扫描、合并和关闭操作。
fn render_dedupe_footer(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, count: usize, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if ui.button(palette.t("重新扫描", "Rescan")).icon(IconName::Refresh).outline().small().clicked() {
            actions.push(UiAction::Governance(GovAction::OpenDedupe));
        }
        if count > 0 && ui.button(palette.t("合并全部组", "Merge all groups")).icon(IconName::GitMerge).primary().small().clicked() {
            actions.push(UiAction::Governance(GovAction::MergeAllDedupe));
        }
        if ui.button(palette.t("关闭", "Close")).ghost().small().clicked() {
            ui.close_dialog("dedupe-lib");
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
                show_dedupe_reason(ui, group, palette);
            });
            ui.text(format_args!("{}{}{}", palette.t("共 ", ""), group.items.len(), palette.t(" 篇", " papers"))).text_sm().muted();
            ui.spacer();
            if ui.button(palette.t("合并此组", "Merge group")).icon(IconName::GitMerge).primary().small().clicked() {
                let dup_ids = group.items.iter().filter(|i| i.id != group.keep_id).map(|i| i.id.clone()).collect();
                actions.push(UiAction::Governance(GovAction::MergeDedupeGroup {
                    keep_id: group.keep_id.clone(),
                    dup_ids,
                }));
            }
        });
        render_duplicate_items(ui, group, palette);
    });
}

/// 显示查重候选与保留条目。
fn render_duplicate_items(ui: &mut Ui<'_>, group: &mut DedupeGroupView, palette: &UiPalette) {
    for item in &group.items {
        let kept = item.id == group.keep_id;
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let lbl = if kept { palette.t("★ 保留主条目", "★ Keep this paper") } else { palette.t("设为主条目", "Keep this paper") };
            let btn = if kept { ui.button(lbl).primary().small() } else { ui.button(lbl).outline().small() };
            if btn.clicked() {
                group.keep_id = item.id.clone();
            }
            ui.column().w_fill().gap(1).children(|ui| {
                ui.text(&item.title).text_sm().font_semibold().truncate();
                let yr = item.year.map(|y| y.to_string()).unwrap_or_else(|| "—".into());
                let pdf = if item.has_pdf { palette.t("有PDF", "PDF") } else { palette.t("无PDF", "No PDF") };
                let detail = if palette.language == crate::UiLanguage::EnUs {
                    format!("{} · {yr} · {pdf} · {} tags · {} notes · Score {}", item.authors, item.tag_count, item.note_count, item.score)
                } else { format!("{} · {yr} · {pdf} · {}标签 · {}笔记 · 完整度{}", item.authors, item.tag_count, item.note_count, item.score) };
                ui.text(detail).text_sm().muted().truncate();
            });
        });
    }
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
        ui.dialog("author-merge").title(palette.t("作者变体合并", "Merge author variants")).children(|ui| {
            let border = ui.theme().border;
            ui.column().w(460).gap(10).children(|ui| {
                author_hint(ui, state, palette);
                ui.scroll().w_fill().max_h(310).gap(8).children(|ui| {
                    for group in &mut state.gov.author_groups {
                        render_author_group_card(ui, group, palette, border, actions);
                    }
                });
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(palette.t("关闭", "Close")).primary().small().clicked() {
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

/// 说明作者合并影响范围。
fn author_hint(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let hint = if state.gov.author_groups.is_empty() {
        palette.t("未检测到大小写、姓名顺序或缩写差异的作者变体。", "No author variants found by case, name order or initials.").to_owned()
    } else if palette.language == crate::UiLanguage::EnUs {
        format!("Found {} groups of author variants. Select variants and confirm the canonical name to update the affected papers.", state.gov.author_groups.len())
    } else {
        format!("检测到 {} 组作者变体：勾选待合并写法并确认规范作者名，批量写回相关文献。", state.gov.author_groups.len())
    };
    ui.text(hint).text_sm().muted();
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
            ui.text(palette.t("规范名", "Canonical name")).text_sm().muted();
            ui.text_input(&mut group.canonical).w_fill().small();
            let chosen: Vec<String> = group.variants.iter().filter(|v| v.selected).map(|v| v.name.clone()).collect();
            if ui.button(palette.t("合并此组", "Merge group")).icon(IconName::Users).primary().small().disabled(chosen.is_empty()).clicked() {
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

/// 显示查重依据。
fn show_dedupe_reason(ui: &mut Ui<'_>, group: &DedupeGroupView, palette: &UiPalette) {
    let reason = match group.reason.as_str() {
        "PDF 指纹" => palette.t("PDF 指纹", "PDF fingerprint"),
        "相似条目" => palette.t("相似条目", "Similar papers"),
        other => other,
    };
    ui.text(reason).text_sm().text_color(palette.amber_text).font_semibold();
}
