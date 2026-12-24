//! 中间筛选栏与文献矩阵虚拟化 8 列表格（支持拖拽列宽、拖拽行归类与 Winc 风格右键菜单）。

use crate::research_view::t;
#[path = "center_rows.rs"]
mod rows;
#[path = "center_table.rs"]
mod paper_table;
use crate::center_views::{render_empty_state, render_entity_hits_body, render_table_footer};
use crate::{governance_bars::render_bulk_action_bar, governance_types::GovAction};
use crate::paper_row::TableDisplayModel;
use crate::state::{ExtraTableColumn, UiAction, UiViewState, table_sort};
use crate::state_actions::SelectionAction;
use crate::state_types::{ResultViewMode, StatusFilter};
use crate::{UiPalette, WorkspaceAction};
use cpui::{Align, IconName, Sort, TableColumn, Ui};
use litboard_types::PaperId;
/// 按中栏宽度分配搜索与筛选行。
pub(crate) fn render_filter_bar(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, focused: bool) {
    let width = ui.available_width();
    let base = if state.language == crate::UiLanguage::EnUs { 750.0 } else { 602.0 };
    let extra = if state.has_active_filters() { 60.0 } else { 0.0 };
    let enlarged = f32::from(state.settings.font_scale_pct.saturating_sub(100));
    let split = width < base + extra + 3.0 * enlarged || !state.fulltext_status.is_empty() && state.fulltext_enabled;
    let compact = width < 970.0;
    let gap = if !split && width < 720.0 { 3 } else { 6 };
    ui.column().w_fill().gap(4).children(|ui| {
        ui.row().w_fill().gap(gap).items_center().children(|ui| {
            search_field(ui, state, actions, compact, focused);
            render_search_tools(ui, state, palette, actions, compact);
            if !split { render_filter_switches(ui, state, actions); }
        });
        if split {
            ui.flow().w_fill().gap(6).items_center().children(|ui| {
                render_filter_switches(ui, state, actions);
                render_fulltext_status(ui, state, palette);
            });
        }
    });
}

/// 渲染检索与选择快捷按钮。
fn render_search_tools(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, compact: bool) {
    if ui.button("BibKey").icon(IconName::Key).icon_only().ghost().small().tooltip(palette.t("按 bibkey 检索", "Search by BibKey")).clicked() {
        state.gov.bibkey_search_open = true;
    }
    if ui.button(palette.t("语法", "Syntax")).icon(IconName::Help).icon_only().ghost().small().tooltip(palette.t("检索语法速查", "Search syntax")).clicked() {
        state.search_help_open = true;
    }
    if ui.button(palette.t("快捷键", "Shortcuts")).icon(IconName::Keyboard).icon_only().ghost().small().tooltip(palette.t("键盘快捷键速查 (?)", "Keyboard shortcuts (?)")).clicked() {
        state.gov.shortcuts_open = true;
    }
    let all = !state.visible_papers.is_empty() && state.gov.checked_ids.len() >= state.visible_papers.len();
    let select = if all { palette.t("清空选择", "Clear selection") } else { palette.t("全选当前筛选文献", "Select all results") };
    if ui.button(select).icon(IconName::SquareCheck).icon_only().ghost().small().tooltip(select).clicked() {
        actions.push(UiAction::Governance(if all { GovAction::ClearChecked } else { GovAction::SelectAllVisible }));
    }
    render_fulltext_toggle(ui, state, palette, actions, compact);
}

/// 渲染筛选选项与清除入口。
fn render_filter_switches(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    render_status_and_view_segs(ui, state, actions);
    let clear = t(state.language, "清除", "Clear");
    if state.has_active_filters() && ui.button(clear).icon(IconName::Close).ghost().small()
        .tooltip(t(state.language, "清除所有筛选条件", "Clear all filters")).clicked()
    {
        actions.push(UiAction::ClearAllFilters);
    }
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
fn render_fulltext_status(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    if state.fulltext_enabled && !state.fulltext_status.is_empty() {
        ui.row().px(6).py(2).rounded(999).bg(palette.accent_soft).children(|ui| {
            ui.text(&state.fulltext_status).text_sm().text_color(palette.accent_text);
        });
    }
}

/// 切换状态和结果视图。
fn render_status_and_view_segs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    let mut status_idx = state.status_filter.as_index();
    if ui.segmented(&mut status_idx).small().children(|g| {
        g.item(0, t(state.language, "全部", "All"));
        g.item(1, t(state.language, "未读", "Unread"));
        g.item(2, t(state.language, "在读", "Reading"));
    }) {
        actions.push(UiAction::SetStatusFilter(StatusFilter::from_index(status_idx)));
    }
    let mut view_idx = state.result_view.as_index();
    if ui.segmented(&mut view_idx).small().children(|g| {
        g.item(0, t(state.language, "文献", "Papers"));
        g.item(1, t(state.language, "批注", "Marks"));
        g.item(2, t(state.language, "笔记", "Notes"));
        g.item(3, t(state.language, "附件", "Files"));
    }) {
        actions.push(UiAction::SetResultView(ResultViewMode::from_index(view_idx)));
    }
}
/// 渲染文献矩阵主卡片（带微投影层次、操作条、虚拟表与底栏）。
pub(crate) fn render_table_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column()
        .fill()
        .rounded(12)
        .bg(palette.glass_panel)
        .border(1, palette.glass_rim)
        .overflow_hidden()
        .children(|ui| {
            if let Some(reason) = &state.search_error {
                let label = palette.t("检索语法有误，已按普通子串搜索", "Invalid syntax. Searching for literal text");
                ui.text(format!("{label} · {reason}")).text_sm().text_color(palette.amber_text);
            }
            if state.result_view == ResultViewMode::Papers { render_bulk_action_bar(ui, state, palette, actions); }
            match state.result_view {
                ResultViewMode::Papers => render_papers_body(ui, state, palette, actions),
                _ => render_entity_hits_body(ui, state, palette, actions),
            }
            render_table_footer(ui, state, palette, actions);
        });
}

/// 按语言和中栏宽度构建文献表头。
fn build_table_columns(state: &UiViewState, width: f32, extra_cols: (bool, bool, bool, bool)) -> Vec<TableColumn<'static>> {
    let en = state.language == crate::UiLanguage::EnUs;
    let compact = width < 875.0;
    let (status, authors, year, venue) = match (compact, en) {
        (true, true) if width < 690.0 => (64, 66, 50, 58),
        (true, true) => (84, 84, 60, 70),
        (true, false) => (54, 60, 50, 70),
        (false, true) => (84, 110, 60, 116),
        (false, false) => (66, 110, 58, 116),
    };
    let title = TableColumn::new(t(state.language, "标题", "Title")).sortable().resizable();
    // 两侧面板挤压中栏时保留题名空间，右侧各列仍可横向滚动。
    let title = if extra_cols != (false, false, false, false) { title.w(240) }
        else if compact { title.w(160) } else { title.w_fill() };
    let mut columns = vec![
        TableColumn::new("PDF").w(if compact { 50 } else { 68 }).align(Align::Center),
        title,
        TableColumn::new(t(state.language, "状态", "Status")).w(status).sortable().resizable(),
        TableColumn::new(t(state.language, "作者", "Authors")).w(authors).sortable().resizable(),
        TableColumn::new(t(state.language, "年份", "Year")).w(year).align(Align::End).sortable().resizable(),
        TableColumn::new(t(state.language, if compact { "期刊/会议" } else { "期刊 / 会议" }, "Venue")).w(venue).sortable().resizable(),
        TableColumn::new(t(state.language, "分区", "Rank")).w(if compact { 92 } else { 122 }).sortable().resizable(),
        TableColumn::new(t(state.language, "评分", "Rating")).w(76).sortable().resizable(),
    ];
    let mut index = 0;
    columns.retain(|_| { index += 1; state.column_layout.shown(index - 1) });
    columns.extend(table_sort::visible_extra_columns(extra_cols).map(|column| extra_table_header(state, column)));
    columns
}

/// 渲染扩展表头并启用排序。
fn extra_table_header(state: &UiViewState, column: ExtraTableColumn) -> TableColumn<'static> {
    let lang = state.language;
    match column {
        ExtraTableColumn::Tags => TableColumn::new(t(lang, "标签", "Tags")).w(100).resizable(),
        ExtraTableColumn::Added => TableColumn::new(t(lang, "添加时间", "Added")).w(82),
        ExtraTableColumn::Updated => TableColumn::new(t(lang, "修改时间", "Modified")).w(82),
        ExtraTableColumn::Doi => TableColumn::new("DOI").w(116).resizable(),
    }.sortable().resizable()
}

/// 渲染文献表格和选择。
fn render_papers_body(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    if state.visible_papers.is_empty() {
        render_empty_state(ui, state, palette, actions);
        return;
    }
    let extra_cols = state.extra_columns();
    let columns = build_table_columns(state, ui.available_width(), extra_cols);
    render_sorted_table(ui, state, palette, &columns, extra_cols, actions);
}

/// 在固定字段与可见表头之间转换排序。
fn render_sorted_table(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette,
    columns: &[TableColumn<'static>], extra_cols: (bool, bool, bool, bool), actions: &mut Vec<UiAction>,
) {
    let previous = state.table_sort;
    let keys = state.column_layout.visible_keys(extra_cols);
    let visible = previous.filter(|_| !state.search_relevance_order)
        .and_then(|sort| table_sort::visible_sort(sort, extra_cols))
        .and_then(|mut sort| {
            let key = crate::state::table_preferences::KEYS.get(previous?.column)?;
            sort.column = keys.iter().position(|k| k == key)?;
            Some(sort)
        });
    state.table_sort = visible;
    let display = TableDisplayModel::build(&state.visible_papers, &state.expanded_paper_ids);
    paper_table::render(ui, state, palette, columns, extra_cols, &display, actions);
    let clicked = state.table_sort;
    state.table_sort = previous;
    if clicked != visible {
        actions.push(UiAction::Workspace(WorkspaceAction::SortLibrary(clicked_sort(clicked, previous, extra_cols, &keys))));
    }
}

/// 将可见列号映射回固定排序字段。
fn clicked_sort(clicked: Option<Sort>, previous: Option<Sort>, extras: (bool, bool, bool, bool), keys: &[&str]) -> Option<Sort> {
    let fields = &crate::state::table_preferences::KEYS;
    let hidden = 8 - keys.iter().filter(|key| fields[..8].contains(key)).count();
    let clicked = clicked.map(|mut sort| {
        let key = keys[sort.column];
        let fixed = fields.iter().position(|k| *k == key).unwrap_or_default();
        sort.column = if fixed < 8 { fixed } else { sort.column + hidden };
        sort
    });
    table_sort::clicked_sort(clicked, previous, extras)
}

/// 即使焦点行未变化，Ctrl 点击也必须交给稳定 ID 选区处理。
fn paper_click_selection(ui: &Ui<'_>, clicked: Option<(PaperId, bool)>, prev: Option<usize>, current: Option<usize>) -> (Option<usize>, Option<UiAction>) {
    let Some((id, secondary)) = clicked else { return (prev, None); };
    let action = UiAction::Selection(SelectionAction::Paper {
        id, additive: !secondary && ui.input().command, range: !secondary && ui.input().shift,
    });
    (current, Some(action))
}

/// 渲染关键词与筛选入口。
fn search_field(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>, compact: bool, focused: bool) {
    let prev = state.search_query.len();
    let show_help = state.search_focused && !crate::shortcuts_handler::dialog_open(ui, state)
        && crate::shortcuts_handler::question_key(ui);
    let original = show_help.then(|| state.search_query.clone());
    let search_resp = ui
        .text_input(&mut state.search_query)
        .icon(IconName::Search)
        .clearable()
        .placeholder(if compact { t(state.language, "搜索文献…", "Search…") } else { t(state.language, "搜索标题、作者、摘要…", "Search title, author, abstract…") })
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
    advanced_search(ui, state, actions, compact);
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
