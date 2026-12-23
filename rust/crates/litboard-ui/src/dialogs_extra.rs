//! 工具弹窗集合：添加文献、引用生成、多格式导出、粘贴 BibTeX、检索语法速查与扩展桥。
//! 每个弹窗均置于独立 `ui.key(...)` 作用域中，确保 Overlay ID 稳定不漂移。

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
    service_dialogs::render_update(ui, state, palette, actions);
    render_add_dialog(ui, state, actions);
    render_cite_dialog(ui, state, palette, actions);
    render_export_dialog(ui, state, palette, actions);
    render_paste_bibtex_dialog(ui, state, actions);
    render_search_help_dialog(ui, state, palette, actions);
    render_integration_dialogs(ui, state, palette, actions);
    render_governance_dialogs(ui, state, palette, actions);
    render_governance_extra_dialogs(ui, state, palette, actions);
    render_governance_more_dialogs(ui, state, palette, actions);
}

/// 渲染快速/手动添加文献弹窗（支持 DOI / arXiv / 标题在线检索补全自动回填）。
fn render_add_dialog(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-add-dialog", |ui| {
        sync_dialog_flag(ui, "add-paper", state.add_dialog_open);
        ui.dialog("add-paper").title("添加文献").children(|ui| {
            render_add_dialog_body(ui, state, actions);
        });
        if ui.dialog_dismissed("add-paper") {
            state.add_dialog_open = false;
        }
    });
}

/// 渲染添加文献弹窗表单主体与在线检索补全按钮。
fn render_add_dialog_body(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.column().w_fill().gap(8).children(|ui| {
        ui.text("粘贴 DOI / arXiv ID / 论文标题，可联网自动检索补全：").text_sm().muted();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text_input(&mut state.add_draft.quick_input)
                .placeholder("如 10.1038/s41586-021-03819-2 / arXiv:1706.03762 / 标题…")
                .w_fill()
                .small();
            let busy = state.integrations.enrich.add_lookup_busy;
            let lbl = if busy { "检索中…" } else { "在线检索补全" };
            if ui.button(lbl).icon(IconName::Search).outline().small().disabled(busy).clicked() {
                let q = state.add_draft.quick_input.clone();
                actions.push(UiAction::Integration(IntegrationAction::LookupAddPaperOnline(q)));
            }
        });
        ui.text(&state.integrations.enrich.add_lookup_status).text_sm().muted();
        ui.text_input(&mut state.add_draft.title).placeholder("标题（留空则沿用上方输入）").w_fill().small();
        ui.text_input(&mut state.add_draft.authors).placeholder("作者（分号或逗号分隔）").w_fill().small();
        ui.row().w_fill().gap(6).children(|ui| {
            ui.text_input(&mut state.add_draft.year).placeholder("年份").w(90).small();
            ui.text_input(&mut state.add_draft.venue).placeholder("期刊 / 会议").w_fill().small();
            ui.text_input(&mut state.add_draft.doi).placeholder("DOI").w(150).small();
        });
        ui.textarea(&mut state.integrations.enrich.add_abstract)
            .placeholder("摘要（在线检索补全后自动回填，也可手动输入）")
            .w_fill()
            .multiline(3);
        ui.row().w_fill().gap(8).justify_end().children(|ui| {
            if ui.button("取消").ghost().small().clicked() {
                ui.close_dialog("add-paper");
                state.add_dialog_open = false;
            }
            if ui.button("添加到文献库").icon(IconName::Plus).primary().small().clicked() {
                actions.push(UiAction::SubmitAddPaper(state.add_draft.clone()));
                ui.close_dialog("add-paper");
                state.add_dialog_open = false;
            }
        });
    });
}

/// 渲染多样式引用生成弹窗（APA / GB/T 7714 / MLA / BibTeX 一键复制）。
fn render_cite_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-cite-dialog", |ui| {
        sync_dialog_flag(ui, "cite-paper", state.cite_dialog_open);
        let paper_id = state.selected_paper().map(|p| p.id.clone());
        ui.dialog("cite-paper").title("生成学术引用").children(|ui| {
            ui.column().w(480).gap(10).children(|ui| {
                if paper_id.is_none() || state.citation_previews.is_empty() {
                    ui.text("请先在文献列表中选中一篇文献。").muted();
                } else if let Some(pid) = paper_id.clone() {
                    for (label, style, text) in &state.citation_previews {
                        ui.column().w_fill().p(8).gap(4).rounded(8).bg(palette.surface_2).children(|ui| {
                            ui.row().w_fill().items_center().children(|ui| {
                                ui.text(label).text_sm().font_semibold().text_color(palette.accent_text);
                                ui.spacer();
                                if ui.button("复制").icon(IconName::Copy).ghost().small().clicked() {
                                    actions.push(UiAction::CopyFormattedCitation(pid.clone(), *style));
                                }
                            });
                            ui.text(text).text_sm();
                        });
                    }
                }
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button("关闭").primary().small().clicked() {
                        ui.close_dialog("cite-paper");
                        state.cite_dialog_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("cite-paper") {
            state.cite_dialog_open = false;
        }
    });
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
        ui.dialog("export-lib").title("导出文献数据").children(|ui| {
            ui.column().w(480).gap(10).children(|ui| {
                render_export_formats(ui, state, actions);
                ui.scroll().w_fill().h(170).p(8).rounded(8).bg(palette.surface_2).children(|ui| {
                    let preview = if state.export_preview.is_empty() { "当前筛选范围暂无可导出条目。" } else { &state.export_preview };
                    ui.text(preview).text_sm().mono();
                });
                render_export_buttons(ui, state, actions);
            });
        });
        if ui.dialog_dismissed("export-lib") {
            state.export_dialog_open = false;
        }
    });
}

/// 选择导出格式并刷新预览。
fn render_export_formats(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().gap(6).children(|ui| {
        for (fmt, label) in [
            (ExportFormat::Bibtex, "BibTeX"), (ExportFormat::Ris, "RIS"), (ExportFormat::CslJson, "CSL-JSON"),
            (ExportFormat::Csv, "CSV (Excel)"), (ExportFormat::JsonBackup, "JSON 备份"),
        ] {
            let btn = if state.export_format == fmt { ui.button(label).primary() } else { ui.button(label).outline() };
            if btn.small().clicked() {
                state.export_format = fmt;
                actions.push(UiAction::SelectExportFormat(fmt));
            }
        }
    });
}

/// 提供独立的保存和复制入口。
fn render_export_buttons(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if ui.button("导出 Word (.docx)").icon(IconName::FileText).outline().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::RequestExportWordDocx));
        }
        ui.spacer();
        if ui.button("关闭").ghost().small().clicked() {
            ui.close_dialog("export-lib");
            state.export_dialog_open = false;
        }
        if ui.button("复制导出结果").icon(IconName::Copy).outline().small().clicked() {
            actions.push(UiAction::ExecuteExport(state.export_format));
        }
        if ui.button("保存文件").icon(IconName::Download).primary().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::RequestLibraryExport(state.export_format)));
        }
    });
}

/// 渲染粘贴 BibTeX 导入弹窗。
fn render_paste_bibtex_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-paste-bibtex", |ui| {
        sync_dialog_flag(ui, "paste-bibtex", state.paste_dialog_open);
        ui.dialog("paste-bibtex").title("粘贴 BibTeX 导入").children(|ui| {
            ui.column().w(460).gap(10).children(|ui| {
                ui.textarea(&mut state.paste_bibtex_text)
                    .placeholder("@article{key2025,\n  title = {...},\n  author = {...},\n  year = {2025}\n}")
                    .w_fill()
                    .multiline(7);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button("取消").ghost().small().clicked() {
                        ui.close_dialog("paste-bibtex");
                        state.paste_dialog_open = false;
                    }
                    if ui.button("解析并导入").icon(IconName::Download).primary().small().clicked() {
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

/// 渲染检索语法速查弹窗（支持点击示例一键填入检索框）。
fn render_search_help_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-search-help", |ui| {
        sync_dialog_flag(ui, "search-help", state.search_help_open);
        ui.dialog("search-help").title("智能检索语法速查").children(|ui| {
            ui.column().w(460).gap(8).children(|ui| {
                ui.text("点击下方任一示例可立即应用到搜索框：").text_sm().muted();
                for (expr, desc) in [
                    ("missing:doi", "筛选缺少 DOI 的文献"),
                    ("missing:abstract", "筛选缺少摘要的文献"),
                    ("status:reading", "仅看在读文献"),
                    ("year>=2024", "筛选 2024 年及以后发表"),
                    ("tag:Rust", "按标签精准过滤"),
                    ("ann(text:架构)", "命中 PDF 批注摘录内容"),
                ] {
                    ui.row().w_fill().px(8).py(5).gap(8).items_center().rounded(7).bg(palette.surface_2).children(|ui| {
                        if ui.button(expr).outline().small().clicked() {
                            actions.push(UiAction::SearchChanged(expr.into()));
                            ui.close_dialog("search-help");
                            state.search_help_open = false;
                        }
                        ui.text(desc).text_sm().muted();
                    });
                }
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button("关闭").primary().small().clicked() {
                        ui.close_dialog("search-help");
                        state.search_help_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("search-help") {
            state.search_help_open = false;
        }
    });
}
