//! 组织检索工具与虚拟文献表，保留列设置、排序和稳定选区。

use crate::research_view::t;
#[path = "center_rows.rs"]
mod rows;
#[path = "center_table.rs"]
mod paper_table;
#[path = "center_filters.rs"]
mod filters;
pub(crate) use filters::render_filter_bar;
use crate::center_views::{render_empty_state, render_entity_hits_body, render_table_footer};
use crate::governance_bars::render_bulk_action_bar;
use crate::paper_row::TableDisplayModel;
use crate::state::{ExtraTableColumn, UiAction, UiViewState, table_sort};
use crate::state_actions::SelectionAction;
use crate::state_types::ResultViewMode;
use crate::{UiPalette, WorkspaceAction};
use cpui::{Align, Font, FontWeight, Sort, TableColumn, Ui};
use litboard_types::PaperId;
/// 渲染结果、批量操作和底栏。
pub(crate) fn render_table_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column()
        .fill()
        .rounded(7)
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
fn build_table_columns(ui: &mut Ui<'_>, state: &UiViewState, extra_cols: (bool, bool, bool, bool)) -> Vec<TableColumn<'static>> {
    let width = ui.available_width();
    let compact = width < 760.0;
    let fields = table_specs(ui, state, compact);
    let title = title_width(width, compact, &fields, state, extra_cols);
    let mut columns = fields.into_iter().enumerate().filter(|(i, _)| state.column_layout.shown(*i))
        .map(|(i, (label, default))| {
            let column = TableColumn::new(label).w(if i == 1 { title } else { default });
            match i {
                0 => column.align(Align::Center),
                4 => column.align(Align::End).sortable().resizable(),
                _ => column.sortable().resizable(),
            }
        }).collect::<Vec<_>>();
    columns.extend(table_sort::visible_extra_columns(extra_cols).map(|column| {
        let (label, width) = extra_table_spec(state, column);
        TableColumn::new(label).w(width).sortable().resizable()
    }));
    columns
}

/// 为表头文字和排序箭头预留宽度。
fn table_specs(ui: &Ui<'_>, state: &UiViewState, compact: bool) -> [(&'static str, f32); 8] {
    let lang = state.language;
    let size = ui.theme().font_size_sm;
    let fit = |label, limits: [f32; 2]| {
        let measured = ui.font_system().measure(Font::ui(size).weight(FontWeight::BOLD), label);
        (label, (measured + size + 5.0).max(limits[usize::from(!compact)]))
    };
    [
        ("PDF", rows::first_column_width(ui)),
        (t(lang, "标题", "Title"), 0.0),
        fit(t(lang, "状态", "Status"), [43.0, 58.0]),
        fit(t(lang, "作者", "Authors"), [55.0, 89.0]),
        fit(t(lang, "年份", "Year"), [49.0, 58.0]),
        fit(t(lang, if compact { "期刊" } else { "期刊 / 会议" }, "Venue"), [61.0, 108.0]),
        fit(t(lang, "分区", "Rank"), [63.0, 86.0]),
        fit(t(lang, "评分", "Rating"), [54.0, 58.0]),
    ]
}

/// 让题名优先占用剩余宽度。
fn title_width(width: f32, compact: bool, fields: &[(&str, f32); 8], state: &UiViewState, extras: (bool, bool, bool, bool)) -> f32 {
    let count = if compact { 7 } else { 8 };
    let shown = (0..count).filter(|&i| state.column_layout.shown(i));
    let extra = table_sort::visible_extra_columns(extras);
    let extra_count = table_sort::visible_extra_columns(extras).count();
    let gaps = 12.0 * (shown.clone().count() + extra_count + 1) as f32 + if compact { 0.0 } else { 8.0 };
    let regular = shown.filter(|&i| i != 1).map(|i| saved_or_default_width(state, i, fields[i].1));
    let extra = extra.map(|i| saved_or_default_width(state, i as usize, extra_table_spec(state, i).1));
    let metadata: f32 = regular.chain(extra).sum();
    let zoom_room = if width < 550.0 { f32::from(state.settings.font_scale_pct.saturating_sub(115)) } else { 0.0 };
    let minimum = if compact { (210.0 - (width - 455.0).max(0.0) * 0.43 - zoom_room).max(154.0) } else { 230.0 };
    (width - metadata - gaps).max(minimum)
}

/// 宽度预算优先使用用户手工设置。
fn saved_or_default_width(state: &UiViewState, column: usize, default: f32) -> f32 {
    let key = crate::state::table_preferences::KEYS[column];
    state.column_layout.widths.get(key).map_or(default, |&stored| f32::from(stored))
}

/// 为扩展列共用表头文案和宽度规格。
fn extra_table_spec(state: &UiViewState, column: ExtraTableColumn) -> (&'static str, f32) {
    let lang = state.language;
    match column {
        ExtraTableColumn::Tags => (t(lang, "标签", "Tags"), 100.0),
        ExtraTableColumn::Added => (t(lang, "添加时间", "Added"), 82.0),
        ExtraTableColumn::Updated => (t(lang, "修改时间", "Modified"), 82.0),
        ExtraTableColumn::Doi => ("DOI", 116.0),
    }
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
    let columns = build_table_columns(ui, state, extra_cols);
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
