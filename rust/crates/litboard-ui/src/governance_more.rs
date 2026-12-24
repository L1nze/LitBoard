//! 扩展治理 UI：表格列设置、批量重命名 PDF、按 bibkey 检索、清空全部数据确认与左侧已保存检索。
//! 所有新增弹窗均置于独立 `ui.key("overlay-...", ...)` 作用域中隔离 Overlay ID。

use crate::dialogs::sync_dialog_flag;
use crate::research_view::t;
use crate::governance_types::GovAction;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染列设置、批量重命名 PDF、按 bibkey 检索与清空全部数据四项治理弹窗。
pub(crate) fn render_governance_more_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_column_settings_dialog(ui, state);
    render_bulk_rename_dialog(ui, state, palette, actions);
    bibkey_search::render(ui, state, actions);
    render_clear_all_dialog(ui, state, palette, actions);
}

/// 设置文献列显隐和恢复默认。
fn render_column_settings_dialog(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.key("overlay-column-settings", |ui| {
        sync_dialog_flag(ui, "column-settings", state.gov.columns_open);
        ui.dialog("column-settings").title(t(state.language, "文献表列设置", "Paper table columns")).children(|ui| {
            ui.column().w(460).gap(8).children(|ui| {
                ui.text(t(state.language, "勾选要显示的元数据列", "Select metadata columns to show")).text_sm().muted();
                basic_column_choices(ui, state);
                ui.checkbox(&mut state.gov.show_col_tags, t(state.language, "标签（Tags）", "Tags"));
                ui.checkbox(&mut state.gov.show_col_added, t(state.language, "添加时间（Added）", "Added"));
                ui.checkbox(&mut state.gov.show_col_updated, t(state.language, "修改时间（Updated）", "Modified"));
                ui.checkbox(&mut state.gov.show_col_doi, t(state.language, "DOI 标识符", "DOI"));
                ui.row().w_fill().justify_end().pt(4).children(|ui| {
                    if ui.button(t(state.language, "恢复默认列", "Reset columns")).outline().small().clicked() { state.reset_table_columns(); }
                    if ui.button(t(state.language, "完成", "Done")).primary().small().clicked() {
                        ui.close_dialog("column-settings");
                        state.gov.columns_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("column-settings") {
            state.gov.columns_open = false;
        }
    });
}

/// 控制普通列，保留题名与附件入口。
fn basic_column_choices(ui: &mut Ui<'_>, state: &mut UiViewState) {
    let keys = &crate::state::table_preferences::KEYS[2..8];
    ui.flow().w_fill().gap(8).children(|ui| {
        for (&key, name) in keys.iter().zip([t(state.language, "状态", "Status"), t(state.language, "作者", "Authors"), t(state.language, "年份", "Year"), t(state.language, "期刊/会议", "Venue"), t(state.language, "分区", "Rank"), t(state.language, "评分", "Rating")]) {
            let hidden = &mut state.column_layout.hidden;
            let mut show = !hidden.contains(key);
            if ui.checkbox(&mut show, name).changed() {
                if show { hidden.remove(key); } else { hidden.insert(key.into()); }
            }
        }
    });
}

/// 渲染「批量重命名 PDF」模板弹窗（默认 `{author} - {year} - {title}`，自动消毒文件名）。
fn render_bulk_rename_dialog(
    ui: &mut Ui<'_>, state: &mut UiViewState,
    palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-bulk-rename", |ui| {
        sync_dialog_flag(ui, "bulk-rename-pdf", state.gov.bulk_rename_open);
        let n = state.gov.checked_ids.len();
        ui.dialog("bulk-rename-pdf").title(if palette.language == crate::UiLanguage::EnUs { format!("Rename PDFs ({n} selected)") } else { format!("批量重命名 PDF（已选 {n} 篇）") }).children(|ui| {
            ui.column().w(460).gap(9).children(|ui| {
                rename_preview(ui, state, palette);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(palette.t("取消", "Cancel")).ghost().small().clicked() {
                        ui.close_dialog("bulk-rename-pdf");
                        state.gov.bulk_rename_open = false;
                    }
                    if ui.button(palette.t("执行重命名", "Rename")).icon(IconName::Edit).primary().small().disabled(n == 0).clicked() {
                        let tpl = state.gov.bulk_rename_template.clone();
                        actions.push(UiAction::Governance(GovAction::BulkRenamePdfs { template: tpl }));
                        ui.close_dialog("bulk-rename-pdf");
                        state.gov.bulk_rename_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("bulk-rename-pdf") {
            state.gov.bulk_rename_open = false;
        }
    });
}

/// 生成重命名模板实时示例文件名。
fn preview_rename_template(tpl: &str) -> String {
    let raw = if tpl.trim().is_empty() { "{author} - {year} - {title}" } else { tpl.trim() };
    let sample = raw.replace("{author}", "Chen").replace("{year}", "2025").replace("{title}", "Local_First_Rust");
    format!("{sample}.pdf")
}

#[path = "bibkey_search.rs"]
mod bibkey_search;

/// 渲染「清空全部数据…」二次确认弹窗（须输入「清空」防误触）。
fn render_clear_all_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-clear-all", |ui| {
        sync_dialog_flag(ui, "clear-all-data", state.gov.clear_all_open);
        ui.dialog("clear-all-data").title(palette.t("清空全部数据", "Clear all data")).children(|ui| {
            ui.column().w(440).gap(10).children(|ui| {
                clear_all_warning(ui, state, palette);
                clear_all_buttons(ui, state, palette, actions);
            });
        });
        if ui.dialog_dismissed("clear-all-data") {
            state.gov.clear_all_open = false;
            state.gov.clear_all_confirm_text.clear();
        }
    });
}

/// 提示清空范围及原有确认词。
fn clear_all_warning(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    ui.column().w_fill().p(8).rounded(7).bg(palette.danger_soft).children(|ui| {
        ui.text(palette.t("高危操作：将清空当前 SQLite 文献库内的全部文献、笔记、目录、已保存检索与标签配色，且不可撤销。", "This permanently deletes all papers, notes, folders, saved searches and tag colors in this SQLite library. This cannot be undone.")).text_sm();
    });
    ui.text(palette.t("请输入「清空」以确认继续：", "Type 清空 to confirm.")).text_sm().muted();
    ui.text_input(&mut state.gov.clear_all_confirm_text).placeholder(palette.t("输入 清空", "Type 清空")).w_fill().small();
}

/// 展示命名模板与实际示例。
fn rename_preview(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    ui.text(palette.t("可用占位符：{author}（第一作者）、{year}（年份）、{title}（标题）；非法字符自动安全清理。", "Use {author} (first author), {year} and {title}. Invalid characters are removed automatically.")).text_sm().muted();
    ui.text_input(&mut state.gov.bulk_rename_template).placeholder("{author} - {year} - {title}").w_fill().small();
    let preview = preview_rename_template(&state.gov.bulk_rename_template);
    ui.column().w_fill().p(8).rounded(7).bg(palette.surface_2).children(|ui| {
        ui.text(palette.t("命名示例预览", "Example filename")).text_sm().muted();
        ui.text(preview).text_sm().mono();
    });
}

/// 校验确认词并处理取消或清空。
fn clear_all_buttons(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let ready = state.gov.clear_all_confirm_text.trim() == "清空";
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if ui.button(palette.t("取消", "Cancel")).ghost().small().clicked() {
            state.gov.clear_all_confirm_text.clear();
            ui.close_dialog("clear-all-data");
            state.gov.clear_all_open = false;
        }
        if ui.button(palette.t("确认清空全部数据", "Confirm deletion of all data")).icon(IconName::Trash).danger().small().disabled(!ready).clicked() {
            state.gov.clear_all_confirm_text.clear();
            actions.push(UiAction::Governance(GovAction::ClearAllData));
            ui.close_dialog("clear-all-data");
            state.gov.clear_all_open = false;
        }
    });
}
