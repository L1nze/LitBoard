//! 扩展治理 UI：表格列设置、批量重命名 PDF、按 bibkey 检索、清空全部数据确认与左侧已保存检索。
//! 所有新增弹窗均置于独立 `ui.key("overlay-...", ...)` 作用域中隔离 Overlay ID。

use crate::dialogs::sync_dialog_flag;
use crate::governance_types::GovAction;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, IconName, Ui};

/// 渲染列设置、批量重命名 PDF、按 bibkey 检索与清空全部数据四项治理弹窗。
pub(crate) fn render_governance_more_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_column_settings_dialog(ui, state);
    render_bulk_rename_dialog(ui, state, palette, actions);
    render_bibkey_search_dialog(ui, state, actions);
    render_clear_all_dialog(ui, state, palette, actions);
}

/// 渲染文献表「列设置」弹窗（实时开关标签 / 添加时间 / 修改时间 / DOI 扩展列）。
fn render_column_settings_dialog(ui: &mut Ui<'_>, state: &mut UiViewState) {
    ui.key("overlay-column-settings", |ui| {
        sync_dialog_flag(ui, "column-settings", state.gov.columns_open);
        ui.dialog("column-settings").title("文献表列设置").children(|ui| {
            ui.column().w(460).gap(8).children(|ui| {
                ui.text("勾选要显示在文献矩阵右侧的扩展元数据列：").text_sm().muted();
                ui.checkbox(&mut state.gov.show_col_tags, "标签（Tags）");
                ui.checkbox(&mut state.gov.show_col_added, "添加时间（Added）");
                ui.checkbox(&mut state.gov.show_col_updated, "修改时间（Updated）");
                ui.checkbox(&mut state.gov.show_col_doi, "DOI 标识符");
                ui.row().w_fill().justify_end().pt(4).children(|ui| {
                    if ui.button("完成").primary().small().clicked() {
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

/// 渲染「批量重命名 PDF」模板弹窗（默认 `{author} - {year} - {title}`，自动消毒文件名）。
fn render_bulk_rename_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-bulk-rename", |ui| {
        sync_dialog_flag(ui, "bulk-rename-pdf", state.gov.bulk_rename_open);
        let n = state.gov.checked_ids.len();
        ui.dialog("bulk-rename-pdf").title(format!("批量重命名 PDF（已选 {n} 篇）")).children(|ui| {
            ui.column().w(460).gap(9).children(|ui| {
                ui.text("可用占位符：{author}（第一作者）、{year}（年份）、{title}（标题）；非法字符自动安全清理。").text_sm().muted();
                ui.text_input(&mut state.gov.bulk_rename_template).placeholder("{author} - {year} - {title}").w_fill().small();
                let preview = preview_rename_template(&state.gov.bulk_rename_template);
                ui.column().w_fill().p(8).rounded(7).bg(palette.surface_2).children(|ui| {
                    ui.text("命名示例预览").text_sm().muted();
                    ui.text(preview).text_sm().mono();
                });
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button("取消").ghost().small().clicked() {
                        ui.close_dialog("bulk-rename-pdf");
                        state.gov.bulk_rename_open = false;
                    }
                    if ui.button("执行重命名").icon(IconName::Edit).primary().small().disabled(n == 0).clicked() {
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

/// 渲染「按 bibkey 检索」快捷弹窗（支持逗号或空格分隔多个 citekey）。
fn render_bibkey_search_dialog(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-bibkey-search", |ui| {
        sync_dialog_flag(ui, "bibkey-search", state.gov.bibkey_search_open);
        ui.dialog("bibkey-search").title("按 bibkey 检索").children(|ui| {
            ui.column().w(440).gap(9).children(|ui| {
                ui.text("支持多个引用键，用逗号或空格分隔（如 lovelace1843, turing1950）：").text_sm().muted();
                let resp = ui.text_input(&mut state.gov.bibkey_input).placeholder("输入一个或多个 bibkey…").w_fill().small().response();
                let submit = resp.submitted();
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button("取消").ghost().small().clicked() {
                        ui.close_dialog("bibkey-search");
                        state.gov.bibkey_search_open = false;
                    }
                    if ui.button("检索").icon(IconName::Search).primary().small().clicked() || submit {
                        let query = compile_bibkey_query(&state.gov.bibkey_input);
                        if !query.is_empty() {
                            actions.push(UiAction::SearchChanged(query));
                        }
                        ui.close_dialog("bibkey-search");
                        state.gov.bibkey_search_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("bibkey-search") {
            state.gov.bibkey_search_open = false;
        }
    });
}

/// 将逗号/空格分隔的 bibkey 列表编译为合法 `litboard-query` 检索串。
fn compile_bibkey_query(raw: &str) -> String {
    raw.split([',', '，', ';', '；', ' ', '\t'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|k| format!("key:{k}"))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// 渲染「清空全部数据…」二次确认弹窗（须输入「清空」防误触）。
fn render_clear_all_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-clear-all", |ui| {
        sync_dialog_flag(ui, "clear-all-data", state.gov.clear_all_open);
        ui.dialog("clear-all-data").title("清空全部数据").children(|ui| {
            ui.column().w(440).gap(10).children(|ui| {
                ui.column().w_fill().p(8).rounded(7).bg(palette.danger_soft).children(|ui| {
                    ui.text("高危操作：将清空当前 SQLite 文献库内的全部文献、笔记、目录、已保存检索与标签配色，且不可撤销。").text_sm();
                });
                ui.text("请输入「清空」以确认继续：").text_sm().muted();
                ui.text_input(&mut state.gov.clear_all_confirm_text).placeholder("输入 清空").w_fill().small();
                let ready = state.gov.clear_all_confirm_text.trim() == "清空";
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button("取消").ghost().small().clicked() {
                        state.gov.clear_all_confirm_text.clear();
                        ui.close_dialog("clear-all-data");
                        state.gov.clear_all_open = false;
                    }
                    if ui.button("确认清空全部数据").icon(IconName::Trash).danger().small().disabled(!ready).clicked() {
                        state.gov.clear_all_confirm_text.clear();
                        actions.push(UiAction::Governance(GovAction::ClearAllData));
                        ui.close_dialog("clear-all-data");
                        state.gov.clear_all_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("clear-all-data") {
            state.gov.clear_all_open = false;
            state.gov.clear_all_confirm_text.clear();
        }
    });
}

/// 渲染左侧栏「已保存检索（Saved Searches）」可折叠区块（支持保存当前检索、一键应用与删除）。
pub(crate) fn render_saved_searches_section(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let caret = if state.gov.saved_searches_collapsed { IconName::ChevronRight } else { IconName::ChevronDown };
    ui.row().w_fill().items_center().gap(4).children(|ui| {
        if ui.button("已保存检索").icon(caret).ghost().small().clicked() {
            state.gov.saved_searches_collapsed = !state.gov.saved_searches_collapsed;
        }
        ui.spacer();
        ui.text(format_args!("{}", state.gov.saved_searches.len())).text_sm().muted().tabular_nums(true);
        if ui.button("保存检索").icon(IconName::Bookmark).icon_only().ghost().small().tooltip("将当前检索条件保存为智能检索").clicked() {
            state.gov.save_search_open = !state.gov.save_search_open;
            state.gov.saved_searches_collapsed = false;
        }
    });
    if state.gov.saved_searches_collapsed {
        return;
    }
    if state.gov.save_search_open {
        render_save_search_inline_form(ui, state, palette, actions);
    }
    let items = state.gov.saved_searches.clone();
    ui.column().w_fill().gap(2).children(|ui| {
        if items.is_empty() {
            ui.text("点击书签图标保存当前检索").text_sm().muted();
            return;
        }
        for s in items.iter().take(8) {
            let active = state.search_query.trim() == s.query.trim();
            let bg = if active { palette.accent_soft } else { Color::hex(0).alpha(0.0) };
            let (_, resp) = ui.row().w_fill().h(25).px(6).gap(4).items_center().rounded(6).bg(bg)
                .hover(|st| st.bg(palette.surface_2)).children_with_response(|ui| {
                    ui.icon(IconName::Bookmark).size(12).text_color(palette.accent_text);
                    ui.text(&s.name).text_sm().truncate();
                    ui.spacer();
                    if ui.button("删").icon(IconName::Close).icon_only().ghost().small().tooltip("删除此已保存检索").clicked() {
                        actions.push(UiAction::Governance(GovAction::DeleteSavedSearch(s.id.clone())));
                    }
                });
            if resp.hovered() { ui.set_cursor(CursorIcon::Pointer); }
            if resp.clicked() { actions.push(UiAction::SearchChanged(s.query.clone())); }
        }
    });
}

/// 渲染行内「保存当前检索」命名表单。
fn render_save_search_inline_form(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border_strong;
    ui.column().w_fill().p(6).gap(5).rounded(7).bg(palette.card_bg).border(1, border).children(|ui| {
        let resp = ui.text_input(&mut state.gov.save_search_name).placeholder("命名此智能检索…").w_fill().small().response();
        let can_save = !state.gov.save_search_name.trim().is_empty() && !state.search_query.trim().is_empty();
        ui.row().w_fill().gap(5).justify_end().children(|ui| {
            if ui.button("取消").ghost().small().clicked() {
                state.gov.save_search_open = false;
            }
            if ui.button("保存").primary().small().disabled(!can_save).clicked() || (resp.submitted() && can_save) {
                let name = std::mem::take(&mut state.gov.save_search_name);
                actions.push(UiAction::Governance(GovAction::SaveCurrentSearch {
                    name: name.trim().to_owned(),
                    query: state.search_query.trim().to_owned(),
                }));
                state.gov.save_search_open = false;
            }
        });
    });
}
