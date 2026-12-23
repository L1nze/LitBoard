//! 中间筛选栏与文献矩阵虚拟化 8 列表格（支持拖拽列宽、拖拽行归类与 Winc 风格右键菜单）。

use crate::{DragPaper, research_view::t};
use crate::center_views::{
    handle_table_keyboard, render_empty_state, render_entity_hits_body, render_row_context_menu,
    render_table_footer,
};
use crate::{governance_bars::render_bulk_action_bar, governance_types::GovAction};
use crate::paper_row::{
    TableDisplayModel, TableDisplayRow, format_fulltext_badge, format_ts_date,
    handle_table_selection, render_attachment_subrow,
};
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::{FolderItemView, LibraryScope, ResultViewMode, StatusFilter};
use crate::theme::{UiPalette, rank_chip_colors};
use cpui::{Align, IconName, TableColumn, Ui};
use litboard_types::PaperId;
/// 渲染智能检索与状态/结果视图筛选条。
pub(crate) fn render_filter_bar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        search_field(ui, state, actions);
        if ui.button("BibKey").icon(IconName::Key).icon_only().ghost().small().tooltip("按 bibkey 检索").clicked() {
            state.gov.bibkey_search_open = true;
        }
        if ui.button(t(state.language, "语法", "Syntax")).icon(IconName::Help).icon_only().ghost().small().tooltip("检索语法速查").clicked() {
            state.search_help_open = true;
        }
        if ui.button(t(state.language, "快捷键", "Shortcuts")).icon(IconName::Keyboard).icon_only().ghost().small().tooltip("键盘快捷键速查 (?)").clicked() {
            state.gov.shortcuts_open = true;
        }
        let all_checked = !state.visible_papers.is_empty() && state.gov.checked_ids.len() >= state.visible_papers.len();
        if ui.button(t(state.language, "全选", "Select all")).icon(IconName::SquareCheck).icon_only().ghost().small().tooltip(if all_checked { "清空选择" } else { "全选当前筛选文献" }).clicked() {
            actions.push(UiAction::Governance(if all_checked { GovAction::ClearChecked } else { GovAction::SelectAllVisible }));
        }
        render_fulltext_toggle(ui, state, palette, actions);
        render_status_and_view_segs(ui, state, actions);
        if state.has_active_filters()
            && ui.button(t(state.language, "清除", "Clear")).icon(IconName::Close).ghost().small().tooltip("清除所有筛选条件").clicked()
        {
            actions.push(UiAction::ClearAllFilters);
        }
    });
}
/// 渲染全文检索开关按钮与命中提示。
fn render_fulltext_toggle(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let compact = ui.window_size().0 < 1680.;
    let btn = if state.fulltext_enabled {
        ui.button(t(state.language, "全文检索", "Full text")).icon(IconName::FileSearch).primary().small()
    } else {
        ui.button(t(state.language, "全文检索", "Full text")).icon(IconName::FileSearch).ghost().small()
    };
    let btn = if compact { btn.icon_only() } else { btn };
    if btn.tooltip(palette.t("全文检索", "Full text search")).clicked() {
        actions.push(UiAction::ToggleFulltextSearch);
    }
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
            render_bulk_action_bar(ui, state, palette, actions);
            match state.result_view {
                ResultViewMode::Papers => render_papers_body(ui, state, palette, actions),
                _ => render_entity_hits_body(ui, state, palette, actions),
            }
            render_table_footer(ui, state, palette, actions);
        });
}

/// 按语言构建文献表头。
fn build_table_columns(state: &UiViewState, compact: bool, extra_cols: (bool, bool, bool, bool)) -> Vec<TableColumn<'static>> {
    let en = state.language == crate::UiLanguage::EnUs;
    let title = TableColumn::new(t(state.language, "标题", "Title")).sortable().resizable();
    let mut columns = vec![
        TableColumn::new("PDF").w(68).align(Align::Center),
        if extra_cols == (false, false, false, false) { title.w_fill() } else { title.w(240) },
        TableColumn::new(t(state.language, "状态", "Status")).w(if en { 84 } else { 66 }).sortable(),
        TableColumn::new(t(state.language, "作者", "Authors")).w(if compact { if en { 84 } else { 72 } } else { 110 }).sortable().resizable(),
        TableColumn::new(t(state.language, "年份", "Year")).w(58).align(Align::End).sortable(),
        TableColumn::new(t(state.language, "期刊 / 会议", "Venue")).w(if compact { 84 } else { 116 }).sortable().resizable(),
        TableColumn::new(t(state.language, "分区", "Rank")).w(if compact { 92 } else { 122 }).sortable().resizable(),
        TableColumn::new(t(state.language, "评分", "Rating")).w(76).sortable(),
    ];
    if extra_cols.0 { columns.push(TableColumn::new(t(state.language, "标签", "Tags")).w(100).resizable()); }
    if extra_cols.1 { columns.push(TableColumn::new(t(state.language, "添加时间", "Added")).w(82)); }
    if extra_cols.2 { columns.push(TableColumn::new(t(state.language, "修改时间", "Modified")).w(82)); }
    if extra_cols.3 { columns.push(TableColumn::new("DOI").w(116).resizable()); }
    columns
}

/// 渲染文献表格和选择。
fn render_papers_body(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if state.visible_papers.is_empty() { render_empty_state(ui, state, palette, actions); return; }
    if !state.gov.any_dialog_open() { handle_table_keyboard(ui, state, actions); }
    let extra_cols = (state.gov.show_col_tags, state.gov.show_col_added, state.gov.show_col_updated, state.gov.show_col_doi);
    let columns = build_table_columns(state, ui.available_width() < 790.0 || ui.window_size().0 < 1380.0, extra_cols);
    let display = TableDisplayModel::build(&state.visible_papers, &state.expanded_paper_ids);
    let mut display_sel = state.selected_row.and_then(|pi| display.paper_to_display(pi));
    let (prev_disp, in_trash, is_dark) = (display_sel, state.scope == LibraryScope::Trash, state.theme_preset.is_dark());
    let (checked_ids, expanded_ids, folders) = (&state.gov.checked_ids, &state.expanded_paper_ids, &state.folders);
    let mut toggle_expand: Option<PaperId> = None;
    let resp = ui.table(&columns, display.len()).row_height(34).h_fill().selected(&mut display_sel).sort(&mut state.table_sort).show(|row, d_idx| match display.get(d_idx) {
        Some(TableDisplayRow::Paper(pi)) => {
            let (p, row_resp) = (&state.visible_papers[pi], row.response());
            let flags = (pi % 2 == 1 && state.selected_row != Some(pi), in_trash, is_dark, checked_ids.contains(&p.id));
            render_table_row(row, p, palette, &row_resp, flags, extra_cols, folders, expanded_ids.contains(&p.id), &mut toggle_expand, actions);
        }
        Some(TableDisplayRow::Attachment { paper_idx, att_idx }) => {
            let p = &state.visible_papers[paper_idx];
            if let Some(att) = p.attachments.get(att_idx) { render_attachment_subrow(row, &p.id, att, palette, extra_cols, actions); }
        }
        None => {}
    });
    if let Some(pid) = toggle_expand && !state.expanded_paper_ids.remove(&pid) { state.expanded_paper_ids.insert(pid); }
    handle_table_selection(state, &display, prev_disp, display_sel, resp.activated(), actions);
}

/// 渲染文献行、附件入口和右键菜单。
#[allow(clippy::too_many_arguments)]
fn render_table_row(
    row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, palette: &UiPalette, row_resp: &cpui::Response,
    flags: (bool, bool, bool, bool), extra_cols: (bool, bool, bool, bool), folders: &[FolderItemView],
    is_expanded: bool, toggle_expand: &mut Option<PaperId>, actions: &mut Vec<UiAction>,
) {
    let (is_alt, in_trash, is_dark, mut checked) = flags;
    let stripe_w = row_resp.rect().w.max(960.0);
    row.cell(|ui| {
        ui.row().w_fill().h(34).gap(2).items_center().children(|ui| {
            if is_alt { ui.column().absolute().left(-12).top(0).w(stripe_w).h(34).bg(palette.row_alt); }
            if ui.checkbox(&mut checked, "").changed() { actions.push(UiAction::Governance(GovAction::ToggleCheckPaper(p.id.clone()))); }
            if p.attachments.is_empty() { ui.column().w(16); }
            else if ui.button(if is_expanded { "⌄" } else { "›" }).w(16).ghost().small()
                .tooltip(palette.t("展开/收起附件列表", "Toggle files")).clicked() { *toggle_expand = Some(p.id.clone()); }
            render_pdf_badge(ui, p, palette);
        });
    });
    render_title_cell(row, p, palette, actions);
    row.cell(|ui| render_status_dot(ui, &p.status, palette));
    row.text(&p.authors).muted().truncate();
    row.text(p.year.map(|y| y.to_string()).unwrap_or_default()).muted().tabular_nums(true);
    row.text(&p.venue).muted().truncate();
    row.cell(|ui| render_rank_pill(ui, &p.journal_rank, is_dark));
    row.cell(|ui| {
        render_rating_stars(ui, p.rating, palette);
        ui.drag_source(row_resp, || DragPaper { paper_id: p.id.clone(), title: p.title.clone() });
        render_row_context_menu(ui, row_resp, p, folders, in_trash, actions);
    });
    render_extra_cells(row, p, extra_cols);
}

/// 只为已开启的附加列格式化数据。
fn render_extra_cells(row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, extra_cols: (bool, bool, bool, bool)) {
    if extra_cols.0 { row.text(p.tags.join(", ")).muted().truncate(); }
    if extra_cols.1 { row.text(format_ts_date(p.added_at)).muted().tabular_nums(true); }
    if extra_cols.2 { row.text(format_ts_date(p.updated_at)).muted().tabular_nums(true); }
    if extra_cols.3 { row.text(&p.doi).muted().truncate(); }
}

/// 渲染标题单元格（全文检索命中时在右侧追加可点击 `全文 ×N（第 1,3 页）` 胶囊且不挤压后续列）。
fn render_title_cell(row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if p.fulltext_hit_pages.is_empty() {
        row.text(&p.title).truncate();
        return;
    }
    let badge = format_fulltext_badge(&p.fulltext_hit_pages);
    let target_page = p.fulltext_hit_pages[0].saturating_sub(1);
    row.cell(|ui| {
        ui.row().w_fill().gap(6).items_center().overflow_hidden().children(|ui| {
            ui.text(&p.title).w_fill().truncate();
            let (_, pill) = ui.row().px(6).py(1).rounded(999).bg(palette.accent_soft).children_with_response(|ui| {
                ui.text(badge).text_size(11).text_color(palette.accent_text).font_semibold();
            });
            if pill.clicked() {
                actions.push(UiAction::OpenPaperAtPage { paper_id: p.id.clone(), page_index: target_page });
            }
        });
    });
}

/// 渲染 PDF 本地/在线图标状态（严格对齐发布版 `.attachment-state`）。
fn render_pdf_badge(ui: &mut Ui<'_>, p: &PaperRowView, palette: &UiPalette) {
    if p.has_local_pdf {
        ui.icon(IconName::FileText).size(14).text_color(palette.bar_fill);
    } else if p.has_online_link {
        ui.icon(IconName::Globe).size(13).text_color(palette.accent_text);
    } else {
        ui.text("—").text_sm().muted();
    }
}

/// 显示阅读状态。
fn render_status_dot(ui: &mut Ui<'_>, status: &str, palette: &UiPalette) {
    let reading = status == "reading";
    let dot_color = if reading { palette.bar_fill } else { ui.theme().muted_foreground };
    let label = if reading { palette.t("在读", "Reading") } else { palette.t("未读", "Unread") };
    ui.row().gap(5).items_center().children(|ui| {
        ui.column().w(7).h(7).rounded(999).bg(dot_color);
        ui.text(label).text_sm().text_color(palette.text_secondary);
    });
}

/// 显示期刊分区，悬停时再格式化提示。
fn render_rank_pill(ui: &mut Ui<'_>, rank: &str, is_dark: bool) {
    let mut tokens = rank.split(" | ").map(str::trim).filter(|s| !s.is_empty()).peekable();
    if tokens.peek().is_none() { ui.text("—").text_sm().muted(); return; }
    let has_non_if = tokens.clone().filter(|t| !t.starts_with("IF ")).nth(1).is_some();
    let limit = if ui.window_size().0 < 1380.0 { 2 } else { 3 };
    let (_, resp) = ui.row().gap(2).items_center().children_with_response(|ui| {
        for chip in tokens.filter(|t| !(has_non_if && t.starts_with("IF "))).take(limit) {
            let (bg, border, fg) = rank_chip_colors(chip, is_dark);
            ui.row().px(4).py(1).rounded(4).bg(bg).border(1, border).children(|ui| {
                ui.text(chip).text_size(10).text_color(fg).font_semibold();
            });
        }
    });
    if resp.hovered() { ui.tooltip(&resp, rank.replace(" | ", " · ")); }
}

/// 渲染 5 级星级评分文本（零堆分配常量查找表）。
fn render_rating_stars(ui: &mut Ui<'_>, rating: u8, palette: &UiPalette) {
    const STARS: [&str; 6] = ["☆☆☆☆☆", "★☆☆☆☆", "★★☆☆☆", "★★★☆☆", "★★★★☆", "★★★★★"];
    let filled = rating.min(5) as usize;
    let color = if filled > 0 { palette.amber_text } else { ui.theme().muted_foreground };
    ui.text(STARS[filled]).text_sm().text_color(color);
}

/// 渲染关键词与筛选入口。
fn search_field(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let prev = state.search_query.len();
    let compact = ui.window_size().0 < 1680.;
    let search_resp = ui
        .text_input(&mut state.search_query)
        .icon(IconName::Search)
        .clearable()
        .placeholder(if compact { t(state.language, "搜索文献…", "Search…") } else { t(state.language, "搜索标题、作者、摘要…", "Search title, author, abstract…") })
        .w_fill()
        .small()
        .response();
    if state.reader_workbench.focus_search_requested {
        state.reader_workbench.focus_search_requested = false;
        ui.focus(&search_resp);
    }
    state.search_focused = search_resp.focused();
    if search_resp.changed() || state.search_query.len() != prev {
        actions.push(UiAction::SearchChanged(state.search_query.clone()));
    }
    let filter = ui.button(t(state.language, "条件", "Filters")).icon(IconName::Filter).ghost().small();
    if (if compact { filter.icon_only() } else { filter }).tooltip(t(state.language, "条件查询", "Filters")).clicked() {
        state.gov.query_builder_open = true;
    }
}
