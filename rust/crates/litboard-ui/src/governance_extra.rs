//! 治理弹窗（下）：可视化查询构建器、相关文献互链选择器、快捷键速查与通知中心。
//! 每个弹窗均置于独立 `ui.key("overlay-...", ...)` 中，确保 Overlay ID 稳定不漂移。

use crate::dialogs::sync_dialog_flag;
use crate::governance_types::{
    GovAction, QueryCondRow, QueryField, QueryJoin, build_query_expression,
};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

const JOIN_OPTS: [(QueryJoin, &str); 3] = [
    (QueryJoin::And, "AND"),
    (QueryJoin::Or, "OR"),
    (QueryJoin::Not, "NOT"),
];

const FIELD_OPTS: [(QueryField, &str); 9] = [
    (QueryField::Title, "标题"),
    (QueryField::Author, "作者"),
    (QueryField::Year, "年份"),
    (QueryField::Venue, "期刊/会议"),
    (QueryField::Tag, "标签"),
    (QueryField::Status, "状态"),
    (QueryField::Missing, "缺字段"),
    (QueryField::Annotation, "批注"),
    (QueryField::Note, "笔记"),
];

/// 渲染查询构建器、相关文献选择器、快捷键速查与通知中心四项弹窗。
pub(crate) fn render_governance_extra_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_query_builder_dialog(ui, state, palette, actions);
    render_related_picker_dialog(ui, state, palette, actions);
    render_shortcuts_dialog(ui, state, palette);
    render_issues_dialog(ui, state, palette, actions);
}

/// 渲染可视化查询构建器弹窗（多条件行 + 实时预览 + 一键应用到搜索框）。
fn render_query_builder_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-query-builder", |ui| {
        sync_dialog_flag(ui, "query-builder", state.gov.query_builder_open);
        ui.dialog("query-builder").title("可视化查询构建器").children(|ui| {
            ui.column().w(460).gap(10).children(|ui| {
                ui.text("组合多字段条件生成 litboard-query 表达式（支持 AND / OR / NOT 与批注/笔记条件）。").text_sm().muted();
                render_query_rows(ui, state);
                let preview = build_query_expression(&state.gov.query_rows);
                ui.column().w_fill().p(8).gap(3).rounded(7).bg(palette.surface_2).children(|ui| {
                    ui.text("实时表达式预览").text_sm().muted();
                    let shown = if preview.is_empty() { "（请填写至少一条条件）" } else { &preview };
                    ui.text(shown).text_sm().mono();
                });
                render_query_builder_actions(ui, state, &preview, actions);
            });
        });
        if ui.dialog_dismissed("query-builder") {
            state.gov.query_builder_open = false;
        }
    });
}

/// 渲染查询构建器动态条件行列表。
fn render_query_rows(ui: &mut Ui<'_>, state: &mut UiViewState) {
    if state.gov.query_rows.is_empty() {
        state.gov.query_rows.push(QueryCondRow::default());
    }
    let mut remove_idx = None;
    ui.scroll().w_fill().max_h(210).gap(6).children(|ui| {
        for (idx, row) in state.gov.query_rows.iter_mut().enumerate() {
            ui.row().w_fill().gap(5).items_center().children(|ui| {
                ui.select(&mut row.join, &JOIN_OPTS).w(76).small();
                ui.select(&mut row.field, &FIELD_OPTS).w(96).small();
                render_query_row_value_input(ui, row);
                if ui.button("删").icon(IconName::Close).icon_only().ghost().small().tooltip("删除此条件").clicked() {
                    remove_idx = Some(idx);
                }
            });
        }
    });
    if let Some(idx) = remove_idx {
        state.gov.query_rows.remove(idx);
    }
    ui.row().w_fill().gap(6).children(|ui| {
        if ui.button("添加条件").icon(IconName::Plus).outline().small().clicked() {
            state.gov.query_rows.push(QueryCondRow::default());
        }
        if ui.button("清空条件").ghost().small().clicked() {
            state.gov.query_rows = vec![QueryCondRow::default()];
        }
    });
}

/// 按当前字段类型渲染查询条件的值输入或枚举下拉框。
fn render_query_row_value_input(ui: &mut Ui<'_>, row: &mut QueryCondRow) {
    match row.field {
        QueryField::Year => {
            let ops = [(">=".to_owned(), ">="), ("<=".to_owned(), "<="), ("=".to_owned(), "="), (">".to_owned(), ">"), ("<".to_owned(), "<")];
            ui.select(&mut row.op, &ops).w(66).small();
            ui.text_input(&mut row.value).placeholder("如 2024").w_fill().small();
        }
        QueryField::Status => {
            let opts = [("reading".to_owned(), "在读 (reading)"), ("unread".to_owned(), "未读 (unread)")];
            if row.value != "reading" && row.value != "unread" {
                row.value = "reading".into();
            }
            ui.select(&mut row.value, &opts).w_fill().small();
        }
        QueryField::Missing => {
            let opts = [
                ("doi".to_owned(), "缺 DOI"), ("abstract".to_owned(), "缺摘要"),
                ("pdf".to_owned(), "缺 PDF"), ("venue".to_owned(), "缺期刊"),
                ("notes".to_owned(), "缺笔记"), ("annotations".to_owned(), "缺批注"),
            ];
            if !opts.iter().any(|(k, _)| k == &row.value) {
                row.value = "doi".into();
            }
            ui.select(&mut row.value, &opts).w_fill().small();
        }
        _ => {
            ui.text_input(&mut row.value).placeholder("输入匹配关键词…").w_fill().small();
        }
    }
}

/// 渲染查询构建器底部取消与一键应用按钮。
fn render_query_builder_actions(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    preview: &str,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(8).justify_end().children(|ui| {
        if ui.button("取消").ghost().small().clicked() {
            ui.close_dialog("query-builder");
            state.gov.query_builder_open = false;
        }
        if ui.button("应用到搜索框").icon(IconName::Search).primary().small().disabled(preview.is_empty()).clicked() {
            actions.push(UiAction::SearchChanged(preview.to_owned()));
            ui.close_dialog("query-builder");
            state.gov.query_builder_open = false;
        }
    });
}

/// 渲染相关文献互链选择弹窗（搜索本库文献并添加/解除双向 `related_ids`）。
fn render_related_picker_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-related-picker", |ui| {
        sync_dialog_flag(ui, "related-picker", state.gov.related_picker_open);
        ui.dialog("related-picker").title("管理相关文献互链").children(|ui| {
            let current_id = state.selected_paper().map(|p| p.id.clone());
            ui.column().w(460).gap(10).children(|ui| {
                ui.text_input(&mut state.gov.related_search)
                    .icon(IconName::Search).clearable()
                    .placeholder("按标题或作者搜索本库文献…").w_fill().small();
                let q = state.gov.related_search.trim().to_lowercase();
                let linked: Vec<_> = state.gov.selected_related.iter().map(|r| r.id.clone()).collect();
                let candidates = state.gov.all_active_refs.clone();
                ui.scroll().w_fill().max_h(280).gap(6).children(|ui| {
                    let Some(src_id) = current_id.clone() else {
                        ui.text("请先在文献表中选中一篇文献。").text_sm().muted();
                        return;
                    };
                    for cand in candidates.iter().filter(|c| c.id != src_id) {
                        if !q.is_empty() && !cand.title.to_lowercase().contains(&q) && !cand.authors.to_lowercase().contains(&q) {
                            continue;
                        }
                        let is_linked = linked.contains(&cand.id);
                        ui.row().w_fill().px(8).py(5).gap(6).items_center().rounded(7).bg(palette.surface_2).children(|ui| {
                            ui.column().w_fill().gap(1).children(|ui| {
                                ui.text(&cand.title).text_sm().font_medium().truncate();
                                let yr = cand.year.map(|y| y.to_string()).unwrap_or_else(|| "—".into());
                                ui.text(format_args!("{} · {yr}", cand.authors)).text_sm().muted().truncate();
                            });
                            if is_linked {
                                if ui.button("解除").icon(IconName::Unlink).outline().small().clicked() {
                                    actions.push(UiAction::Governance(GovAction::UnlinkRelatedPaper { source_id: src_id.clone(), target_id: cand.id.clone() }));
                                }
                            } else if ui.button("互链").icon(IconName::Link).primary().small().clicked() {
                                actions.push(UiAction::Governance(GovAction::LinkRelatedPaper { source_id: src_id.clone(), target_id: cand.id.clone() }));
                            }
                        });
                    }
                });
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button("关闭").primary().small().clicked() {
                        ui.close_dialog("related-picker");
                        state.gov.related_picker_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("related-picker") {
            state.gov.related_picker_open = false;
        }
    });
}

/// 渲染键盘快捷键速查弹窗（完整展示文献库单键与自定义组合键绑定）。
fn render_shortcuts_dialog(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    ui.key("overlay-shortcuts", |ui| {
        sync_dialog_flag(ui, "shortcuts-help", state.gov.shortcuts_open);
        let pdf_sc = state.settings.shortcut_pdf_only.clone();
        let bib_sc = state.settings.shortcut_bibkey.clone();
        ui.dialog("shortcuts-help").title("键盘快捷键速查").children(|ui| {
            ui.column().w(460).gap(6).children(|ui| {
                let rows = [
                    ("中键标签 / Ctrl+W", "关闭当前阅读标签页或引文图（兼容 Ctrl+F4）"),
                    ("Ctrl+Tab / 1~9", "循环切换标签页或直达第 1~9 个标签"),
                    ("Ctrl+F / /", "聚焦顶部文献检索框（阅读器内触发文内查找）"),
                    ("Ctrl+N / Ctrl+O", "添加新文献 / 打开本地文件导入对话框"),
                    ("Ctrl+, / Ctrl+B", "打开设置中心 / 收起或展开左侧边栏"),
                    ("Ctrl+\\ / F11", "收起或展开右侧边栏 / 切换全屏显示"),
                    ("j / k 或 ↑ / ↓", "向下 / 向上切换选中文献（Shift 连续多选）"),
                    ("x / s / e / Del", "勾选 / 切换在读 / 批量补全 / 移入回收站"),
                    ("Ctrl+A / Ctrl+Z/Y", "全选可见文献 / 撤销与重做最近变更"),
                    (pdf_sc.as_str(), "切换仅筛选含 PDF 附件文献（可在设置修改）"),
                    (bib_sc.as_str(), "打开按 bibkey 检索弹窗（可在设置修改）"),
                    ("Enter / Esc / ?", "详情抽屉 / 关闭浮层 / 打开本快捷键速查"),
                ];
                ui.scroll().w_fill().max_h(340).gap(5).children(|ui| {
                    for (key, desc) in rows {
                        ui.row().w_fill().px(8).py(4).gap(10).items_center().rounded(6).bg(palette.surface_2).children(|ui| {
                            ui.row().w(122).px(6).py(2).rounded(5).bg(palette.card_bg).children(|ui| { ui.text(key).text_sm().mono().font_semibold(); });
                            ui.text(desc).text_sm();
                        });
                    }
                });
                ui.row().w_fill().justify_end().pt(4).children(|ui| {
                    if ui.button("关闭").primary().small().clicked() { ui.close_dialog("shortcuts-help"); state.gov.shortcuts_open = false; }
                });
            });
        });
        if ui.dialog_dismissed("shortcuts-help") { state.gov.shortcuts_open = false; }
    });
}

/// 渲染通知中心弹窗（保留最近 20 条错误与警告，支持点击复制与清空）。
fn render_issues_dialog(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-issues", |ui| {
        sync_dialog_flag(ui, "issues-center", state.gov.issues_open);
        ui.dialog("issues-center").title("通知中心（最近 20 条）").children(|ui| {
            let issues = state.gov.issues.clone();
            ui.column().w(460).gap(8).children(|ui| {
                ui.text("记录最近的导入警告、操作错误与治理提示，点击复制按钮可复制详情。").text_sm().muted();
                ui.scroll().w_fill().max_h(260).gap(6).children(|ui| {
                    if issues.is_empty() {
                        ui.text("暂无错误或警告记录，文献库运行正常。").text_sm().muted();
                    }
                    for item in &issues {
                        let is_err = item.level == "error";
                        let badge_bg = if is_err { palette.danger_soft } else { palette.amber_soft };
                        let badge_fg = if is_err { ui.theme().danger } else { palette.amber_text };
                        ui.row().w_fill().px(8).py(6).gap(6).items_center().rounded(7).bg(palette.surface_2).children(|ui| {
                            ui.row().px(5).py(1).rounded(999).bg(badge_bg).children(|ui| {
                                ui.text(if is_err { "错误" } else { "警告" }).text_sm().text_color(badge_fg);
                            });
                            ui.column().w_fill().gap(1).children(|ui| {
                                ui.text(&item.message).text_sm();
                                ui.text(&item.time_label).text_sm().muted();
                            });
                            if ui.button("复制").icon(IconName::Copy).icon_only().ghost().small().tooltip("复制详情").clicked() {
                                actions.push(UiAction::Governance(GovAction::CopyIssue(item.message.clone())));
                            }
                        });
                    }
                });
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if !issues.is_empty() && ui.button("清空通知").icon(IconName::Trash).outline().small().clicked() {
                        actions.push(UiAction::Governance(GovAction::ClearIssues));
                    }
                    if ui.button("关闭").primary().small().clicked() {
                        ui.close_dialog("issues-center");
                        state.gov.issues_open = false;
                    }
                });
            });
        });
        if ui.dialog_dismissed("issues-center") {
            state.gov.issues_open = false;
        }
    });
}
