//! 中间主工作区辅助视图：批注/笔记/附件命中列表、空状态新手引导卡、底栏与键盘导航。

use crate::research_view::t;
use crate::settings_actions::SettingsAction;
use crate::state::{UiAction, UiViewState};
use crate::state_types::ResultViewMode;
#[path = "center_context_menu.rs"]
mod context_menu;
pub(crate) use context_menu::{RowMenuSource, render_row_context_menu};
use crate::theme::UiPalette;
use cpui::{IconName, Key, Ui};

/// 展示当前范围内的批注、笔记和附件。
pub(crate) fn render_entity_hits_body(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let (_, area) = ui.scroll().fill().p(10).gap(8).children_with_response(|ui| {
        if state.entity_hits.is_empty() {
            ui.text(palette.t("当前筛选条件下暂无对应条目。", "No results for these filters.")).muted();
            return;
        }
        for hit in &state.entity_hits {
            ui.column().w_fill().p(10).gap(4).rounded(8).bg(palette.page_bg).border(1, border).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.row().px(6).py(1).rounded(999).bg(palette.accent_soft).children(|ui| {
                        ui.text(&hit.badge).text_sm().text_color(palette.accent_text);
                    });
                    ui.text(&hit.title).font_semibold().truncate();
                    ui.spacer();
                    hit_actions(ui, state.result_view, hit, palette, actions);
                });
                ui.text(&hit.paper_title).text_sm().muted();
                if !hit.snippet.is_empty() { ui.text(&hit.snippet).text_sm(); }
            });
        }
    });
    state.library_scroll.entities.sync(ui, &area, false);
}

/// 根据命中类型提供精确定位和编辑入口。
fn hit_actions(ui: &mut Ui<'_>, mode: ResultViewMode, hit: &crate::EntityHitView,
    palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let label = match mode {
        ResultViewMode::Attachments => palette.t("打开附件", "Open file"),
        ResultViewMode::Annotations => palette.t("定位批注", "Go to annotation"),
        ResultViewMode::Notes => palette.t("编辑笔记", "Edit note"),
        ResultViewMode::Papers => return,
    };
    if ui.button(label).link().small().clicked() {
        actions.push(UiAction::OpenSearchHit(Box::new(hit.clone())));
    }
    if mode == ResultViewMode::Notes {
        crate::right_panel::note_open_actions(ui, palette, hit.paper_id.as_ref(), &hit.entity_id, actions);
    }
    let Some(id) = &hit.paper_id else { return };
    if mode == ResultViewMode::Attachments && ui.button(palette.t("定位文件夹", "Show in folder")).link().small().clicked() {
        actions.push(UiAction::RevealAttachmentInFolder { paper_id: id.clone(), attachment_id: hit.attachment_id.clone() });
    }
    if ui.button(palette.t("定位文献", "Show paper")).link().small().clicked() {
        actions.push(UiAction::ShowSearchPaper(id.clone()));
    }
}

/// 渲染空状态新手引导卡片（支持载入示例数据与导入文献）。
pub(crate) fn render_empty_state(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.column().fill().center().p(24).gap(12).children(|ui| {
        ui.icon(IconName::Files).size(28).text_color(palette.accent_text);
        if state.has_result_filters() {
            ui.heading(t(state.language, "未找到匹配的文献", "No matching papers"));
            ui.text(palette.t("可调整关键词、取消年份/标签筛选或切换检索范围。", "Try other keywords, clear year or tag filters, or change the search scope.")).muted();
            if ui.button(t(state.language, "清除全部筛选", "Clear filters")).primary().small().clicked() {
                actions.push(UiAction::ClearAllFilters);
            }
            return;
        }
        if state.selected_folder.is_some() || state.scope != crate::LibraryScope::All {
            ui.heading(palette.t("当前范围暂无文献", "No papers in this view"));
            return;
        }
        ui.heading(palette.t("开始使用 LitBoard 学术工作台", "Welcome to LitBoard"));
        ui.text(palette.t("本地优先文献看板：支持 BibTeX / RIS / CSL-JSON / PDF / EPUB 全离线管理。", "Manage BibTeX, RIS, CSL-JSON, PDF and EPUB files offline.")).muted();
        onboarding(ui, palette, border);
        onboarding_actions(ui, palette, actions);
    });
}

/// 提供示例数据与导入入口。
fn onboarding_actions(ui: &mut Ui<'_>, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().gap(8).children(|ui| {
        if ui.button(palette.t("载入示例数据", "Load sample library")).icon(IconName::Sparkle).primary().small().clicked() {
            actions.push(UiAction::LoadDemoData);
        }
        if ui.button(palette.t("导入文献文件", "Import files")).icon(IconName::FolderOpen).outline().small().clicked() {
            actions.push(UiAction::RequestImportDialog);
        }
    });
}

/// 渲染结果数量、简短提示和列设置。
pub(crate) fn render_table_footer(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let minimum = if state.language == crate::UiLanguage::EnUs { 590.0 } else { 470.0 };
    let compact = ui.available_width() < minimum + 3.0 * f32::from(state.settings.font_scale_pct.saturating_sub(100));
    ui.row().w_fill().px(12).py(5).gap(8).items_center().bg(palette.surface_2).border(1, border).children(|ui| {
        render_footer_count(ui, state, palette);
        if state.result_view != ResultViewMode::Papers { return; }
        render_footer_index_pill(ui, state, palette, actions);
        ui.spacer();
        let help = palette.t("↑↓ 切换 · Enter 抽屉 · 双击阅读", "↑↓ Move · Enter Details · Double-click Read");
        let label = if compact { palette.t("↑↓ · Enter · 双击", "↑↓ · Enter · Double-click") } else { help };
        let hint = ui.text(label).text_sm().muted().truncate().response();
        ui.tooltip(&hint, help);
        if ui.button(t(state.language, "列设置", "Columns")).icon(IconName::Table).ghost().small().tooltip(palette.t("勾选显示扩展列（标签 / 添加时间 / 修改时间 / DOI）", "Show tags, added and modified dates, or DOI")).clicked() {
            state.gov.columns_open = true;
        }
    });
}

/// 保持计数与筛选摘要各自一行。
fn render_footer_count(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let count = if state.result_view == ResultViewMode::Papers {
        format!("{} {} / {}", palette.t("显示", "Showing"), state.visible_papers.len(), state.stats.total_active)
    } else { format!("{} {}", palette.t("命中", "Results"), state.entity_hits.len()) };
    ui.text(count).text_sm().muted().tabular_nums(true).truncate();
    let mut filter = state.selected_year.map(|y| format!("{} {y}", palette.t("年份", "Year"))).unwrap_or_default();
    if let Some(tag) = &state.selected_tag {
        if !filter.is_empty() { filter.push_str(" · "); }
        filter.push('#');
        filter.push_str(tag);
    }
    if !filter.is_empty() {
        let hint = ui.text(&filter).text_sm().muted().truncate().response();
        ui.tooltip(&hint, &filter);
    }
}

/// 在主底栏展示后台全文索引实时进度与取消按钮。
fn render_footer_index_pill(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if !state.settings.pdf_index_running { return; }
    let (done, total) = (state.settings.pdf_index_done, state.settings.pdf_index_total);
    ui.row().px(8).py(2).gap(6).rounded(999).items_center().bg(palette.accent_soft).children(|ui| {
        ui.icon(IconName::FileSearch).size(12).text_color(palette.accent_text);
        ui.text(format_args!("{} {done}/{total}", t(state.language, "索引中", "Indexing")))
            .text_sm().font_semibold().text_color(palette.accent_text).tabular_nums(true);
        if ui.button(t(state.language, "取消", "Cancel")).ghost().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::CancelFulltextIndex));
        }
    });
}

/// 处理文献表上下键导航与回车打开快速详情抽屉（弹窗/抽屉或输入框聚焦时自动屏蔽）。
pub(crate) fn handle_table_keyboard(ui: &Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if table_keyboard_blocked(ui, state) {
        return;
    }
    handle_attachment_keys(ui, state, actions);
    let last = state.visible_papers.len() - 1;
    let next = if !ui.input().shift && ui.key_pressed(Key::Down) {
        Some(state.selected_row.map_or(0, |r| (r + 1).min(last)))
    } else if !ui.input().shift && ui.key_pressed(Key::Up) {
        Some(state.selected_row.map_or(0, |r| r.saturating_sub(1)))
    } else {
        None
    };
    if let Some(row) = next && state.selected_row != Some(row) {
        state.selected_row = Some(row);
        state.paper_selection_anchor = Some(state.visible_papers[row].id.clone());
        actions.push(UiAction::SelectPaper(Some(state.visible_papers[row].id.clone())));
    }
    if ui.key_pressed(Key::Enter) && state.selected_row.is_some() {
        actions.push(UiAction::ToggleDetailDrawer(true));
    }
}

/// 展开或折叠当前行，并刷新展开附件的状态。
fn handle_attachment_keys(ui: &Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if state.folder_has_focus || ui.input().command || ui.input().shift { return; }
    let Some(paper) = state.selected_paper().filter(|p| !p.attachments.is_empty()) else { return; };
    let id = paper.id.clone();
    if ui.key_pressed(Key::Right) && state.expanded_paper_ids.insert(id.clone()) {
        actions.push(UiAction::Governance(crate::GovAction::RefreshPaperAttachments(id)));
    } else if ui.key_pressed(Key::Left) {
        state.expanded_paper_ids.remove(&id);
    }
}

/// 输入框、抽屉及弹窗占用焦点时屏蔽文献表导航。
fn table_keyboard_blocked(ui: &Ui<'_>, state: &UiViewState) -> bool {
    state.visible_papers.is_empty()
        || crate::shortcuts_handler::is_library_shortcuts_blocked(ui, state)
}

/// 显示入门操作。
fn onboarding(ui: &mut Ui<'_>, palette: &UiPalette, border: cpui::Color) {
    ui.row().gap(10).children(|ui| {
        for (num, title, desc) in [
            ("1", palette.t("导入文献", "Import papers"), palette.t("支持 BibTeX / RIS / PDF", "BibTeX, RIS or PDF")),
            ("2", palette.t("阅读批注", "Read and annotate"), palette.t("双击打开内置阅读标签", "Double-click to read")),
            ("3", palette.t("引用写作", "Cite papers"), palette.t("一键生成国标 / APA 引文", "Create GB/T or APA citations")),
        ] {
            ui.column().w(165).p(10).gap(4).rounded(9).bg(palette.page_bg).border(1, border).children(|ui| {
                ui.text(format_args!("{num}. {title}")).font_semibold();
                ui.text(desc).text_sm().muted();
            });
        }
    });
}
