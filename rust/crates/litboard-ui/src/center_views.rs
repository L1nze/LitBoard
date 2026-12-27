//! 中间主工作区辅助视图：批注/笔记/附件命中列表、空状态新手引导卡、底栏与键盘导航。

use crate::research_view::t;
use crate::settings_actions::SettingsAction;
use crate::state::{UiAction, UiViewState};
use crate::state_types::ResultViewMode;
#[path = "center_context_menu.rs"]
mod context_menu;
pub(crate) use context_menu::{RowMenuSource, render_row_context_menu};
use crate::theme::UiPalette;
use cpui::{Align, IconName, Key, Rect, Ui};

/// 展示当前范围内的批注、笔记和附件。
pub(crate) fn render_entity_hits_body(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let (_, area) = ui.scroll().fill().px(14).gap(1).children_with_response(|ui| {
        if state.entity_hits.is_empty() {
            render_empty_state(ui, state, palette, actions);
            return;
        }
        for hit in &state.entity_hits {
            ui.column().w_fill().py(8).gap(4).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text(&hit.title).w_fill().font_semibold().truncate().tooltip(&hit.title);
                    ui.text(&hit.badge).text_sm().text_color(palette.text_secondary);
                });
                ui.text(&hit.paper_title).text_sm().muted().truncate().tooltip(&hit.paper_title);
                if !hit.snippet.is_empty() { ui.text(&hit.snippet).text_sm(); }
                ui.flow().w_fill().gap(5).children(|ui| hit_actions(ui, state.result_view, hit, palette, actions));
            });
            ui.row().w_fill().h(1).bg(palette.gridline.alpha(0.35));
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

/// 按当前检索和目录显示对应空态。
pub(crate) fn render_empty_state(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let compact = ui.available_width() < 380.0;
    ui.column().fill().center().px(14).gap(if compact { 8 } else { 12 }).children(|ui| {
        if state.has_result_filters() {
            let title = if state.result_view == ResultViewMode::Papers { palette.t("未找到匹配的文献", "No matching papers") }
                else { palette.t("未找到匹配的条目", "No matching results") };
            empty_heading(ui, palette, IconName::Search, title);
            if ui.button(t(state.language, "清除全部筛选", "Clear filters")).primary().small().clicked() {
                actions.push(UiAction::ClearAllFilters);
            }
        } else if state.result_view != ResultViewMode::Papers {
            render_empty_hit_type(ui, state.result_view, palette);
        } else if state.selected_folder.is_some() || state.scope != crate::LibraryScope::All {
            render_empty_scope(ui, state, palette, actions);
        } else {
            render_onboarding(ui, palette, actions);
        }
    });
}

/// 显示空目录或内置视图，并提供合适的动作。
fn render_empty_scope(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (icon, title) = match state.scope {
        crate::LibraryScope::Trash => (IconName::Trash, palette.t("回收站为空", "Trash is empty")),
        crate::LibraryScope::Recent => (IconName::History, palette.t("暂无最近阅读", "No recently read papers")),
        crate::LibraryScope::Unfiled => (IconName::Inbox, palette.t("暂无未分类文献", "No unfiled papers")),
        crate::LibraryScope::All => (IconName::FolderOpen, palette.t("此文件夹暂无文献", "This folder is empty")),
    };
    empty_heading(ui, palette, icon, title);
    if state.selected_folder.is_some() && import_button(ui, palette) {
        actions.push(UiAction::RequestImportDialog);
    }
}

/// 根据当前结果类型说明缺少的内容。
fn render_empty_hit_type(ui: &mut Ui<'_>, mode: ResultViewMode, palette: &UiPalette) {
    let title = match mode {
        ResultViewMode::Annotations => palette.t("暂无批注", "No annotations yet"),
        ResultViewMode::Notes => palette.t("暂无笔记", "No notes yet"),
        ResultViewMode::Attachments => palette.t("暂无附件", "No attachments yet"),
        ResultViewMode::Papers => return,
    };
    empty_heading(ui, palette, IconName::Files, title);
}

/// 用主题图标和简短标题呈现常规空态。
fn empty_heading(ui: &mut Ui<'_>, palette: &UiPalette, icon: IconName, title: &str) {
    ui.icon(icon).size(22).text_color(palette.accent_text);
    ui.text(title).text_size(18).font_semibold().text_align(Align::Center);
}

/// 邀请用户导入首批文献或查看样例。
fn render_onboarding(ui: &mut Ui<'_>, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if ui.available_width() >= 165.0 { paper_stack(ui, palette); }
    ui.text(palette.t("建立你的文献库", "Start your library")).text_size(22).font_semibold().text_align(Align::Center);
    let width = ui.available_width().clamp(0.0, 330.0);
    ui.text(palette.t("将 PDF、题录文件或文件夹拖到这里", "Drop PDFs, citation files, or folders here"))
        .w(width).text_align(Align::Center).text_color(palette.text_secondary);
    ui.column().items_center().gap(4).children(|ui| {
        if import_button(ui, palette) {
            actions.push(UiAction::RequestImportDialog);
        }
        if ui.button(palette.t("载入示例数据", "Load sample library")).ghost().small().clicked() {
            actions.push(UiAction::LoadDemoData);
        }
    });
}

/// 绘制空库和空目录共用的导入动作。
fn import_button(ui: &mut Ui<'_>, palette: &UiPalette) -> bool {
    ui.button(palette.t("导入文献文件", "Import files")).icon(IconName::FileOpen).primary().clicked()
}

/// 手绘新文献与稿纸叠放的插图。
fn paper_stack(ui: &mut Ui<'_>, palette: &UiPalette) {
    ui.canvas(120, 82).paint(|p| {
        let ink = palette.accent_text;
        p.rounded(Rect::new(13.0, 13.0, 94.0, 65.0), 26.0, palette.accent_soft);
        for (x, y, width, height) in [(39.0, 6.0, 48.0, 59.0), (31.0, 13.0, 48.0, 59.0)] {
            p.rounded(Rect::new(x, y, width, height), 5.0, ink.alpha(0.35));
            p.rounded(Rect::new(x + 1.0, y + 1.0, width - 2.0, height - 2.0), 4.0, palette.glass_panel);
        }
        for (y, length) in [(26.0, 22.0), (39.0, 28.0), (47.0, 27.0), (55.0, 17.0)] {
            p.line((42.0, y), (42.0 + length, y), if y == 26.0 { 2.0 } else { 1.0 }, ink.alpha(if y == 26.0 { 0.82 } else { 0.46 }));
        }
        p.rounded(Rect::new(70.0, 51.0, 24.0, 24.0), 12.0, palette.bar_fill);
        let mark = palette.glass_panel;
        p.line((77.0, 63.0), (87.0, 63.0), 1.5, mark);
        p.line((82.0, 58.0), (82.0, 68.0), 1.5, mark);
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
        if !state.visible_papers.is_empty() && !compact {
            let hint = ui.text(help).text_sm().muted().truncate().response();
            ui.tooltip(&hint, help);
        }
        if ui.button(t(state.language, "列设置", "Columns")).icon(IconName::Table).ghost().small().tooltip(palette.t("勾选显示扩展列（标签 / 添加时间 / 修改时间 / DOI）", "Show tags, added and modified dates, or DOI")).clicked() {
            state.gov.columns_open = true;
        }
    });
}

/// 显示可见文献或实体命中数量。
fn render_footer_count(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let count = if state.result_view == ResultViewMode::Papers {
        format!("{} {} / {}", palette.t("显示", "Showing"), state.visible_papers.len(), state.stats.total_active)
    } else { format!("{} {}", palette.t("命中", "Results"), state.entity_hits.len()) };
    ui.text(count).text_sm().muted().tabular_nums(true).truncate();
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
