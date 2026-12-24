//! 治理弹窗（下）：可视化查询构建器、相关文献互链选择器、快捷键速查与通知中心。
//! 每个弹窗均置于独立 `ui.key("overlay-...", ...)` 中，确保 Overlay ID 稳定不漂移。

use crate::dialogs::sync_dialog_flag;
use crate::governance_types::GovAction;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

#[path = "query_builder.rs"]
mod query_builder;

/// 渲染查询构建器、相关文献选择器、快捷键速查与通知中心四项弹窗。
pub(crate) fn render_governance_extra_dialogs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    query_builder::render(ui, state, palette, actions);
    render_related_picker_dialog(ui, state, palette, actions);
    render_shortcuts_dialog(ui, state, palette);
    render_issues_dialog(ui, state, palette, actions);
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
        ui.dialog("related-picker").title(palette.t("管理相关文献互链", "Manage related papers")).children(|ui| {
            ui.column().w(460).gap(10).children(|ui| {
                related_choices(ui, state, palette, actions);
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(palette.t("关闭", "Close")).primary().small().clicked() {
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

/// 搜索并管理相关文献。
fn related_choices(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let current_id = state.focused_paper().map(|p| p.id.clone());
    ui.text_input(&mut state.gov.related_search)
        .icon(IconName::Search).clearable()
        .placeholder(palette.t("按标题或作者搜索本库文献…", "Search this library by title or author…")).w_fill().small();
    let q = state.gov.related_search.trim().to_lowercase();
    let linked: Vec<_> = state.gov.selected_related.iter().map(|r| r.id.clone()).collect();
    let candidates = state.gov.all_active_refs.clone();
    ui.scroll().w_fill().max_h(280).gap(6).children(|ui| {
        let Some(src_id) = current_id.clone() else {
            ui.text(palette.t("请先在文献表中选中一篇文献。", "Select a paper in the table first.")).text_sm().muted();
            return;
        };
        for cand in candidates.iter().filter(|c| c.id != src_id) {
            if !q.is_empty() && !cand.title.to_lowercase().contains(&q) && !cand.authors.to_lowercase().contains(&q) {
                continue;
            }
            related_choice(ui, cand, &src_id, linked.contains(&cand.id), palette, actions);
        }
    });
}

/// 显示候选文献及互链操作。
fn related_choice(ui: &mut Ui<'_>, cand: &crate::governance_types::RelatedPaperView, src_id: &litboard_types::PaperId,
    is_linked: bool, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().px(8).py(5).gap(6).items_center().rounded(7).bg(palette.surface_2).children(|ui| {
        ui.column().w_fill().gap(1).children(|ui| {
            ui.text(&cand.title).text_sm().font_medium().truncate();
            let yr = cand.year.map(|y| y.to_string()).unwrap_or_else(|| "—".into());
            ui.text(format_args!("{} · {yr}", cand.authors)).text_sm().muted().truncate();
        });
        if is_linked {
            if ui.button(palette.t("解除", "Unlink")).icon(IconName::Unlink).outline().small().clicked() {
                    actions.push(UiAction::Governance(GovAction::UnlinkRelatedPaper { source_id: src_id.clone(), target_id: cand.id.clone() }));
            }
        } else if ui.button(palette.t("互链", "Link")).icon(IconName::Link).primary().small().clicked() {
            actions.push(UiAction::Governance(GovAction::LinkRelatedPaper { source_id: src_id.clone(), target_id: cand.id.clone() }));
        }
    });
}

/// 汇总固定与自定义快捷键。
fn shortcut_rows<'a>(palette: &UiPalette, pdf_sc: &'a str, bib_sc: &'a str) -> [(&'a str, &'a str); 19] {
    [
        (palette.t("中键标签 / Ctrl+W", "Middle-click tab / Ctrl+W"), palette.t("关闭标签页（兼容 Ctrl+F4）", "Close a tab (also Ctrl+F4)")),
        ("Ctrl+Tab / Ctrl+1–9", palette.t("在当前窗格循环切换或按位置直达标签页", "Cycle or jump to a tab in the current pane")),
        ("Ctrl+T / Ctrl+N", palette.t("新建文献库标签页 / 新建窗口", "New library tab / New window")),
        ("Ctrl+Shift+T", palette.t("恢复最近关闭的标签页或窗口", "Reopen the last closed tab or window")),
        ("Ctrl+;", palette.t("打开标签页列表", "Open the tab list")),
        ("Ctrl+Q", palette.t("退出 LitBoard", "Quit LitBoard")),
        ("Ctrl+F / /", palette.t("聚焦顶部文献检索框（阅读器内触发文内查找）", "Focus library search or find in the reader")),
        ("n / Ctrl+O", palette.t("添加新文献 / 打开本地文件导入对话框", "Add a paper / Import local files")),
        ("Ctrl+, / Ctrl+B", palette.t("打开设置中心 / 收起或展开左侧边栏", "Open settings / Toggle left sidebar")),
        ("Ctrl+\\ / F11", palette.t("收起或展开右侧边栏 / 切换全屏显示", "Toggle right sidebar / Full screen")),
        (palette.t("j / k 或 ↑ / ↓", "j / k or ↑ / ↓"), palette.t("向下 / 向上切换选中文献（Shift 连续多选）", "Move down / up (Shift to select a range)")),
        ("x / s / e / Del", palette.t("勾选 / 切换在读 / 批量补全 / 移入回收站", "Check / Toggle reading / Enrich / Move to Trash")),
        ("Ctrl+A / Ctrl+Z/Y", palette.t("全选可见文献 / 撤销与重做最近变更", "Select visible papers / Undo and redo")),
        (pdf_sc, palette.t("切换仅筛选含 PDF 附件文献（可在设置修改）", "Toggle PDF-only filter (customizable in settings)")),
        (bib_sc, palette.t("打开按 bibkey 检索弹窗（可在设置修改）", "Search by citekey (customizable in settings)")),
        ("← / →", palette.t("折叠或展开当前文献的附件", "Toggle attachments for this paper")),
        ("Esc / Ctrl+Enter", palette.t("取消或保存详情编辑", "Cancel or save edits")),
        ("?", palette.t("搜索框中打开语法速查，文献列表中打开快捷键速查", "Search syntax in the search box, shortcuts in the table")),
        ("Enter / Esc", palette.t("详情抽屉 / 关闭浮层", "Open details / Close overlay")),
    ]
}

/// 渲染键盘快捷键速查弹窗（完整展示文献库单键与自定义组合键绑定）。
fn render_shortcuts_dialog(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    ui.key("overlay-shortcuts", |ui| {
        sync_dialog_flag(ui, "shortcuts-help", state.gov.shortcuts_open);
        let pdf_sc = state.settings.shortcut_pdf_only.clone();
        let bib_sc = state.settings.shortcut_bibkey.clone();
        ui.dialog("shortcuts-help").title(palette.t("键盘快捷键速查", "Keyboard shortcuts")).children(|ui| {
            ui.column().w(460).gap(6).children(|ui| {
                let rows = shortcut_rows(palette, &pdf_sc, &bib_sc);
                ui.scroll().w_fill().max_h(340).gap(5).children(|ui| {
                    for (key, desc) in rows {
                        ui.row().w_fill().px(8).py(4).gap(10).items_center().rounded(6).bg(palette.surface_2).children(|ui| {
                            ui.row().w(122).px(6).py(2).rounded(5).bg(palette.card_bg).children(|ui| { ui.text(key).text_sm().mono().font_semibold(); });
                            ui.text(desc).text_sm().w_fill();
                        });
                    }
                });
                ui.row().w_fill().justify_end().pt(4).children(|ui| {
                    if ui.button(palette.t("关闭", "Close")).primary().small().clicked() { ui.close_dialog("shortcuts-help"); state.gov.shortcuts_open = false; }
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
        ui.dialog("issues-center").title(palette.t("通知中心（最近 20 条）", "Notifications (last 20)")).children(|ui| {
            let issues = state.gov.issues.clone();
            ui.column().w(460).gap(8).children(|ui| {
                ui.text(palette.t("记录最近的导入警告、操作错误与治理提示，点击复制按钮可复制详情。", "Recent import warnings, errors and library notices. Use Copy to copy details.")).text_sm().muted();
                list_issues(ui, &issues, palette, actions);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if !issues.is_empty() && ui.button(palette.t("清空通知", "Clear notifications")).icon(IconName::Trash).outline().small().clicked() {
                        actions.push(UiAction::Governance(GovAction::ClearIssues));
                    }
                    if ui.button(palette.t("关闭", "Close")).primary().small().clicked() {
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

/// 展示通知详情及复制按钮。
fn list_issues(ui: &mut Ui<'_>, issues: &[crate::governance_types::IssueItemView], palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.scroll().w_fill().max_h(260).gap(6).children(|ui| {
        if issues.is_empty() {
            ui.text(palette.t("暂无错误或警告记录，文献库运行正常。", "No errors or warnings.")).text_sm().muted();
        }
        for item in issues {
            let is_err = item.level == "error";
            let badge_bg = if is_err { palette.danger_soft } else { palette.amber_soft };
            let badge_fg = if is_err { ui.theme().danger } else { palette.amber_text };
            ui.row().w_fill().px(8).py(6).gap(6).items_center().rounded(7).bg(palette.surface_2).children(|ui| {
                ui.row().px(5).py(1).rounded(999).bg(badge_bg).children(|ui| {
                    ui.text(if is_err { palette.t("错误", "Error") } else { palette.t("警告", "Warning") }).text_sm().text_color(badge_fg);
                });
                ui.column().w_fill().gap(1).children(|ui| {
                    ui.text(&item.message).text_sm();
                    ui.text(&item.time_label).text_sm().muted();
                });
                if ui.button(palette.t("复制", "Copy")).icon(IconName::Copy).icon_only().ghost().small().tooltip(palette.t("复制详情", "Copy details")).clicked() {
                    actions.push(UiAction::Governance(GovAction::CopyIssue(item.message.clone())));
                }
            });
        }
    });
}
