//! 工具弹窗集合：添加文献、引用生成、多格式导出、粘贴 BibTeX、检索语法速查与扩展桥。
//! 每个弹窗均置于独立 `ui.key(...)` 作用域中，确保 Overlay ID 稳定不漂移。

#[path = "dialogs_add.rs"]
mod dialogs_add;
#[path = "web_snapshot.rs"]
mod web_snapshot;
#[path = "citation_dialog.rs"]
mod citation_dialog;
#[path = "service_dialogs.rs"]
mod service_dialogs;
pub(crate) use service_dialogs::render_update_banner;
use crate::dialogs::sync_dialog_flag;
use crate::governance_dialogs::render_governance_dialogs;
use crate::governance_extra::render_governance_extra_dialogs;
use crate::governance_more::render_governance_more_dialogs;
use crate::integration_dialogs::render_integration_dialogs;
use crate::integration_state::IntegrationAction;
use crate::state::{UiAction, UiViewState};
use crate::state_types::ExportFormat;
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染全部业务工具弹窗。
pub(crate) fn render_tool_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    web_snapshot::render(ui, state, palette);
    service_dialogs::render_update(ui, state, palette, actions);
    dialogs_add::render(ui, state, palette, actions);
    citation_dialog::render_cite_dialog(ui, state, palette, actions);
    render_export_dialog(ui, state, palette, actions);
    render_paste_bibtex_dialog(ui, state, palette, actions);
    render_search_help_dialog(ui, state, palette, actions);
    render_integration_dialogs(ui, state, palette, actions);
    render_governance_dialogs(ui, state, palette, actions);
    render_governance_extra_dialogs(ui, state, palette, actions);
    render_governance_more_dialogs(ui, state, palette, actions);
}

/// 渲染多格式导出弹窗。
fn render_export_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-export-dialog", |ui| {
        sync_dialog_flag(ui, "export-lib", state.export_dialog_open);
        ui.dialog("export-lib").title(palette.t("导出文献数据", "Export library data")).children(|ui| {
            ui.column().w(480).gap(10).children(|ui| {
                render_export_scope(ui, state, palette, actions);
                render_export_formats(ui, state, palette, actions);
                ui.scroll().w_fill().h(170).p(8).rounded(8).bg(palette.surface_2).children(|ui| {
                    let preview = if state.export_preview.is_empty() { palette.t("当前范围暂无可导出条目。", "No items to export in this scope.") } else { &state.export_preview };
                    ui.text(preview).text_sm().mono();
                });
                render_export_buttons(ui, state, palette, actions);
            });
        });
        if ui.dialog_dismissed("export-lib") {
            state.export_dialog_open = false;
        }
    });
}

/// 选择全库、筛选结果或勾选文献。
fn render_export_scope(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    use crate::ExportTarget::*;
    ui.row().gap(6).children(|ui| {
        for (target, label) in [(Library, palette.t("全库", "Entire library")), (Visible, palette.t("当前列表", "Current results")), (Checked, palette.t("已勾选", "Checked"))] {
            let btn = if state.export_target == target { ui.button(label).primary() } else { ui.button(label).outline() };
            if btn.small().clicked() {
                state.export_target = target;
                if state.export_target != Library && state.export_format == ExportFormat::JsonBackup {
                    state.export_format = ExportFormat::Bibtex;
                }
                actions.push(UiAction::SelectExportFormat(state.export_format));
            }
        }
    });
}

/// 选择导出格式并刷新预览。
fn render_export_formats(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().gap(6).children(|ui| {
        for (fmt, label) in [
            (ExportFormat::Bibtex, "BibTeX"), (ExportFormat::Ris, "RIS"), (ExportFormat::CslJson, "CSL-JSON"),
            (ExportFormat::Csv, "CSV (Excel)"), (ExportFormat::JsonBackup, palette.t("JSON 备份", "JSON backup")),
        ] {
            if fmt == ExportFormat::JsonBackup && state.export_target != crate::ExportTarget::Library { continue; }
            let btn = if state.export_format == fmt { ui.button(label).primary() } else { ui.button(label).outline() };
            if btn.small().clicked() {
                state.export_format = fmt;
                actions.push(UiAction::SelectExportFormat(fmt));
            }
        }
    });
}

/// 提供独立的保存和复制入口。
fn render_export_buttons(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if state.export_target == crate::ExportTarget::Library
            && ui.button(palette.t("导出 Word (.docx)", "Export Word (.docx)")).icon(IconName::FileText).outline().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::RequestExportWordDocx));
        }
        ui.spacer();
        if ui.button(palette.t("关闭", "Close")).ghost().small().clicked() {
            ui.close_dialog("export-lib");
            state.export_dialog_open = false;
        }
        if ui.button(palette.t("复制导出结果", "Copy export")).icon(IconName::Copy).outline().small().clicked() {
            actions.push(UiAction::ExecuteExport(state.export_format));
        }
        if ui.button(palette.t("保存文件", "Save file")).icon(IconName::Download).primary().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::RequestLibraryExport(state.export_format)));
        }
    });
}

/// 渲染粘贴 BibTeX 导入弹窗。
fn render_paste_bibtex_dialog(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-paste-bibtex", |ui| {
        sync_dialog_flag(ui, "paste-bibtex", state.paste_dialog_open);
        ui.dialog("paste-bibtex").title(palette.t("粘贴 BibTeX 导入", "Import pasted BibTeX")).children(|ui| {
            ui.column().w(460).gap(10).children(|ui| {
                ui.textarea(&mut state.paste_bibtex_text)
                    .placeholder("@article{key2025,\n  title = {...},\n  author = {...},\n  year = {2025}\n}")
                    .w_fill()
                    .multiline(7);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(palette.t("取消", "Cancel")).ghost().small().clicked() {
                        ui.close_dialog("paste-bibtex");
                        state.paste_dialog_open = false;
                    }
                    if ui.button(palette.t("解析并导入", "Parse and import")).icon(IconName::Download).primary().small().clicked() {
                        let text = std::mem::take(&mut state.paste_bibtex_text);
                        actions.push(UiAction::SubmitPasteBibtex(text));
                        ui.close_dialog("paste-bibtex");
                        state.paste_dialog_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("paste-bibtex") {
            state.paste_dialog_open = false;
        }
    });
}

#[path = "search_help.rs"]
mod search_help;

/// 渲染检索语法速查弹窗（支持点击示例一键填入检索框）。
fn render_search_help_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-search-help", |ui| {
        sync_dialog_flag(ui, "search-help", state.search_help_open);
        ui.dialog("search-help").title(palette.t("智能检索语法速查", "Search syntax")).children(|ui| {
            search_help::render(ui, state, palette, actions);
        });
        if ui.dialog_dismissed("search-help") {
            state.search_help_open = false;
        }
    });
}
