//! 渲染文献库检索与筛选。

use crate::{UiAction, UiPalette, UiViewState, WorkspaceAction};
use crate::governance_types::GovAction;
use crate::research_view::t;
use crate::state_types::{ResultViewMode, StatusFilter};
use cpui::{IconName, Ui};

/// 按中栏宽度分配搜索与筛选行。
pub(crate) fn render_filter_bar(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, focused: bool) {
    let width = ui.available_width();
    let enlarged = f32::from(state.settings.font_scale_pct.saturating_sub(100));
    let compact = width < 565.0 + enlarged * 1.6;
    let wide = width >= 910.0 + enlarged * 3.0;
    ui.column().w_fill().gap(5).children(|ui| {
        ui.row().w_fill().gap(5).items_center().children(|ui| {
            search_field(ui, state, actions, compact, focused);
            render_fulltext_toggle(ui, state, palette, actions, width < 300.0);
            advanced_search(ui, state, actions, compact);
            render_search_tools(ui, state, palette, actions);
            if wide { render_filter_switches(ui, state, actions); }
        });
        render_filter_summary(ui, state, palette, actions, wide);
    });
}

/// 收拢检索帮助与批量选择命令。
fn render_search_tools(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.key("library-search-tools", |ui| search_tools_menu(ui, state, palette, actions));
}

/// 仅在菜单展开时渲染对应命令。
fn search_tools_menu(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let label = palette.t("检索工具", "Search tools");
    let anchor = ui.button(label).icon(IconName::More).icon_only().ghost().small().tooltip(label).response();
    ui.dropdown_menu(&anchor).children(|ui| {
        if ui.menu_item(palette.t("按引用键检索", "Search by citekey")).icon(IconName::Key).clicked() {
            state.gov.bibkey_search_open = true;
        }
        if ui.menu_item(palette.t("检索语法", "Search syntax")).icon(IconName::Help).clicked() {
            state.search_help_open = true;
        }
        if ui.menu_item(palette.t("键盘快捷键", "Keyboard shortcuts")).icon(IconName::Keyboard).clicked() {
            state.gov.shortcuts_open = true;
        }
        let select = palette.t("全选当前筛选文献", "Select all results");
        if ui.menu_item(select).icon(IconName::SquareCheck).disabled(state.visible_papers.is_empty()).clicked() {
            actions.push(UiAction::Governance(GovAction::SelectAllVisible));
        }
        let clear = palette.t("清空选择", "Clear selection");
        if ui.menu_item(clear).icon(IconName::ClearResults).disabled(state.gov.checked_ids.is_empty()).clicked() {
            actions.push(UiAction::Governance(GovAction::ClearChecked));
        }
    });
}

/// 就近显示筛选摘要和全文索引状态。
fn render_filter_summary(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, wide: bool) {
    let active = state.has_active_filters();
    let show_status = state.fulltext_enabled && !state.fulltext_status.is_empty();
    if wide && !active && !show_status { return; }
    ui.flow().w_fill().gap_x(8).gap_y(3).items_center().children(|ui| {
        if !wide { render_filter_switches(ui, state, actions); }
        if let Some(year) = state.selected_year { ui.text(year).text_sm().text_color(palette.accent_text); }
        if let Some(tag) = &state.selected_tag {
            ui.row().max_w(160).children(|ui| {
                ui.text(format!("#{tag}")).text_sm().text_color(palette.accent_text).truncate().tooltip(tag);
            });
        }
        if show_status { render_fulltext_status(ui, &state.fulltext_status, palette); }
        let clear = palette.t("清除筛选", "Clear filters");
        if active && ui.button(clear).icon(IconName::Close).ghost().small().clicked() {
            actions.push(UiAction::ClearAllFilters);
        }
    });
}

/// 渲染全文检索开关。
fn render_fulltext_toggle(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, compact: bool) {
    let btn = if state.fulltext_enabled {
        ui.button(t(state.language, "全文检索", "Full text")).icon(IconName::FileSearch).primary().small()
    } else {
        ui.button(t(state.language, "全文检索", "Full text")).icon(IconName::FileSearch).ghost().small()
    };
    let btn = if compact { btn.icon_only() } else { btn };
    if btn.tooltip(palette.t("全文检索", "Full text search")).clicked() {
        actions.push(UiAction::ToggleFulltextSearch);
    }
}

/// 让全文命中提示跟随筛选项换行。
fn render_fulltext_status(ui: &mut Ui<'_>, text: &str, palette: &UiPalette) {
    let width = ui.available_width();
    ui.row().max_w(width).px(6).py(2).rounded(5).bg(palette.accent_soft).children(|ui| {
        ui.text(text).text_sm().text_color(palette.accent_text).truncate().tooltip(text);
    });
}

/// 切换状态和结果视图。
fn render_filter_switches(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    render_view_switch(ui, state, actions);
    let mut status = state.status_filter.as_index();
    if ui.segmented(&mut status).small().children(|g| {
        g.item(0, t(state.language, "全部", "All"));
        g.item(1, t(state.language, "未读", "Unread"));
        g.item(2, t(state.language, "在读", "Reading"));
    }) {
        actions.push(UiAction::SetStatusFilter(StatusFilter::from_index(status)));
    }
}

/// 按研究对象切换结果类型。
fn render_view_switch(ui: &mut Ui<'_>, state: &UiViewState, actions: &mut Vec<UiAction>) {
    let mut view_idx = state.result_view.as_index();
    if ui.segmented(&mut view_idx).small().children(|g| {
        g.item(0, t(state.language, "文献", "Papers"));
        g.item(1, t(state.language, "批注", "Annotations"));
        g.item(2, t(state.language, "笔记", "Notes"));
        g.item(3, t(state.language, "附件", "Files"));
    }) {
        actions.push(UiAction::SetResultView(ResultViewMode::from_index(view_idx)));
    }
}
/// 渲染关键词与筛选入口。
fn search_field(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>, compact: bool, focused: bool) {
    let prev = state.search_query.len();
    let show_help = state.search_focused && !crate::shortcuts_handler::dialog_open(ui, state)
        && crate::shortcuts_handler::question_key(ui);
    let original = show_help.then(|| state.search_query.clone());
    let placeholder = search_placeholder(state, compact);
    let search_resp = ui
        .text_input(&mut state.search_query)
        .icon(IconName::Search)
        .clearable()
        .placeholder(placeholder)
        .w_fill()
        .small()
        .response();
    if focused && state.reader_workbench.focus_search_requested {
        state.reader_workbench.focus_search_requested = false;
        ui.focus(&search_resp);
    }
    state.search_focused = search_resp.focused() || search_resp.lost_focus();
    if let Some(original) = original {
        state.search_query = original;
        state.search_help_open = true;
    } else if search_resp.changed() || state.search_query.len() != prev {
        actions.push(UiAction::SearchChanged(state.search_query.clone()));
    }
}

/// 明确输入框当前检索对象。
fn search_placeholder(state: &UiViewState, compact: bool) -> &'static str {
    if state.fulltext_enabled { t(state.language, "搜索 PDF 或 EPUB 全文…", "Search full text…") }
    else if compact { t(state.language, "搜索文献…", "Search papers…") }
    else { t(state.language, "搜索题名、作者、摘要…", "Search title, author, or abstract…") }
}

/// 用修饰键选择高级检索的打开位置。
fn advanced_search(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>, compact: bool) {
    let filter = ui.button(t(state.language, "条件", "Filters")).icon(IconName::Filter).ghost().small();
    let tip = t(state.language, "高级检索（Ctrl：新标签，Shift：新窗口）", "Advanced search (Ctrl: new tab, Shift: new window)");
    if !(if compact { filter.icon_only() } else { filter }).tooltip(tip).clicked() { return; }
    if ui.input().shift {
        actions.push(UiAction::Workspace(WorkspaceAction::AdvancedSearchInNewWindow));
    } else if ui.input().command {
        actions.push(UiAction::Workspace(WorkspaceAction::AdvancedSearchInNewTab));
    } else {
        state.gov.query_builder_open = true;
    }
}
