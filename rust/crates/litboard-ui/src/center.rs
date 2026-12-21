//! 中间筛选栏与文献矩阵虚拟化 8 列表格（支持拖拽列宽、拖拽行归类与 Winc 风格右键菜单）。

use crate::DragPaper;
use crate::center_views::{
    handle_table_keyboard, render_empty_state, render_entity_hits_body, render_row_context_menu,
    render_table_footer,
};
use crate::governance_bars::render_bulk_action_bar;
use crate::governance_types::GovAction;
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
        let prev = state.search_query.clone();
        let search_resp = ui
            .text_input(&mut state.search_query)
            .icon(IconName::Search)
            .clearable()
            .placeholder("搜索标题、作者、摘要…")
            .w_fill()
            .small()
            .response();
        if state.reader_workbench.focus_search_requested {
            state.reader_workbench.focus_search_requested = false;
            ui.focus(&search_resp);
        }
        state.search_focused = search_resp.focused();
        if state.search_query != prev {
            actions.push(UiAction::SearchChanged(state.search_query.clone()));
        }
        if ui.button("条件").icon(IconName::Filter).ghost().small().tooltip("可视化查询构建器").clicked() {
            state.gov.query_builder_open = true;
        }
        if ui.button("BibKey").icon(IconName::Key).icon_only().ghost().small().tooltip("按 bibkey 检索").clicked() {
            state.gov.bibkey_search_open = true;
        }
        if ui.button("语法").icon(IconName::Help).icon_only().ghost().small().tooltip("检索语法速查").clicked() {
            state.search_help_open = true;
        }
        if ui.button("快捷键").icon(IconName::Keyboard).icon_only().ghost().small().tooltip("键盘快捷键速查 (?)").clicked() {
            state.gov.shortcuts_open = true;
        }
        let all_checked = !state.visible_papers.is_empty() && state.gov.checked_ids.len() >= state.visible_papers.len();
        if ui.button("全选").icon(IconName::SquareCheck).icon_only().ghost().small().tooltip(if all_checked { "清空选择" } else { "全选当前筛选文献" }).clicked() {
            actions.push(UiAction::Governance(if all_checked { GovAction::ClearChecked } else { GovAction::SelectAllVisible }));
        }
        render_fulltext_toggle(ui, state, palette, actions);
        render_status_and_view_segs(ui, state, actions);
        if state.has_active_filters()
            && ui.button("清除").icon(IconName::Close).ghost().small().tooltip("清除所有筛选条件").clicked()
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
    let btn = if state.fulltext_enabled {
        ui.button("全文检索").icon(IconName::FileSearch).primary().small()
    } else {
        ui.button("全文检索").icon(IconName::FileSearch).ghost().small()
    };
    if btn.tooltip("在 SQLite pdf_text 正文中执行全文检索").clicked() {
        actions.push(UiAction::ToggleFulltextSearch);
    }
    if state.fulltext_enabled && !state.fulltext_status.is_empty() {
        ui.row().px(6).py(2).rounded(999).bg(palette.accent_soft).children(|ui| {
            ui.text(&state.fulltext_status).text_sm().text_color(palette.accent_text);
        });
    }
}

/// 渲染阅读状态分段（全部/未读/在读）与结果视图分段（文献/批注/笔记/附件）。
fn render_status_and_view_segs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    actions: &mut Vec<UiAction>,
) {
    let mut status_idx = state.status_filter.as_index();
    if ui.segmented(&mut status_idx).small().children(|g| {
        g.item(0, "全部");
        g.item(1, "未读");
        g.item(2, "在读");
    }) {
        actions.push(UiAction::SetStatusFilter(StatusFilter::from_index(status_idx)));
    }
    let mut view_idx = state.result_view.as_index();
    if ui.segmented(&mut view_idx).small().children(|g| {
        g.item(0, "文献");
        g.item(1, "批注");
        g.item(2, "笔记");
        g.item(3, "附件");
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
            render_table_footer(ui, state, palette);
        });
}

/// 构建默认 8 列与动态扩展列配置（保持前 8 列排序下标不变）。
fn build_table_columns(extra_cols: (bool, bool, bool, bool)) -> Vec<TableColumn<'static>> {
    let mut columns = vec![
        TableColumn::new("PDF").w(68).align(Align::Center),
        TableColumn::new("标题").w_fill().sortable().resizable(),
        TableColumn::new("状态").w(50).sortable(),
        TableColumn::new("作者").w(84).sortable().resizable(),
        TableColumn::new("年份").w(42).align(Align::End).sortable(),
        TableColumn::new("期刊 / 会议").w(96).sortable().resizable(),
        TableColumn::new("分区").w(122).sortable().resizable(),
        TableColumn::new("评分").w(58).sortable(),
    ];
    if extra_cols.0 { columns.push(TableColumn::new("标签").w(100).resizable()); }
    if extra_cols.1 { columns.push(TableColumn::new("添加时间").w(82)); }
    if extra_cols.2 { columns.push(TableColumn::new("修改时间").w(82)); }
    if extra_cols.3 { columns.push(TableColumn::new("DOI").w(116).resizable()); }
    columns
}

/// 渲染虚拟化可排序可调列宽的文献表格（支持多选勾选、附件展开子行、拖拽归类与右键菜单）。
fn render_papers_body(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if state.visible_papers.is_empty() { render_empty_state(ui, state, palette, actions); return; }
    if !state.gov.any_dialog_open() { handle_table_keyboard(ui, state, actions); }
    let extra_cols = (state.gov.show_col_tags, state.gov.show_col_added, state.gov.show_col_updated, state.gov.show_col_doi);
    let columns = build_table_columns(extra_cols);
    let display = TableDisplayModel::build(&state.visible_papers, &state.expanded_paper_ids);
    let mut display_sel = state.selected_row.and_then(|pi| display.paper_to_display(pi));
    let (prev_disp, in_trash, is_dark) = (display_sel, state.scope == LibraryScope::Trash, state.theme_preset.is_dark());
    let (checked_ids, expanded_ids, folders) = (&state.gov.checked_ids, &state.expanded_paper_ids, &state.folders);
    let mut toggle_expand: Option<PaperId> = None;
    let resp = ui.table(&columns, display.len()).row_height(30).h_fill().selected(&mut display_sel).sort(&mut state.table_sort).show(|row, d_idx| match display.get(d_idx) {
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

/// 填充单行文献矩阵单元格（支持附件展开箭头、全文命中页徽标与右键文件夹归类菜单）。
#[allow(clippy::too_many_arguments)]
fn render_table_row(
    row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, palette: &UiPalette, row_resp: &cpui::Response,
    flags: (bool, bool, bool, bool), extra_cols: (bool, bool, bool, bool), folders: &[FolderItemView],
    is_expanded: bool, toggle_expand: &mut Option<PaperId>, actions: &mut Vec<UiAction>,
) {
    let (is_alt, in_trash, is_dark, mut checked) = flags;
    let stripe_w = row_resp.rect().w.max(960.0);
    row.cell(|ui| {
        ui.row().w_fill().h(30).gap(2).items_center().children(|ui| {
            if is_alt { ui.column().absolute().left(-12).top(0).w(stripe_w).h(30).bg(palette.row_alt); }
            ui.row().w(20).h(30).center().children(|ui| {
                if ui.checkbox(&mut checked, "").changed() { actions.push(UiAction::Governance(GovAction::ToggleCheckPaper(p.id.clone()))); }
            });
            ui.row().w(16).h(30).center().children(|ui| {
                if !p.attachments.is_empty() && ui.button(if is_expanded { "⌄" } else { "›" }).ghost().small().tooltip("展开/收起附件列表").clicked() { *toggle_expand = Some(p.id.clone()); }
            });
            ui.row().w(18).h(30).center().children(|ui| { render_pdf_badge(ui, p, palette); });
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

/// 渲染阅读状态圆点与文字（严格对齐发布版 `.cell-status` + `.status-dot`）。
fn render_status_dot(ui: &mut Ui<'_>, status: &str, palette: &UiPalette) {
    let reading = status == "reading";
    let dot_color = if reading { palette.bar_fill } else { ui.theme().muted_foreground };
    let label = if reading { "在读" } else { "未读" };
    ui.row().gap(5).items_center().children(|ui| {
        ui.column().w(7).h(7).rounded(999).bg(dot_color);
        ui.text(label).text_sm().text_color(palette.text_secondary);
    });
}

/// 渲染期刊多级分区语义胶囊（支持 `1区` / `Top` / `JCR Q1` / `北核` / `IF` 并列着色展示）。
fn render_rank_pill(ui: &mut Ui<'_>, rank: &str, is_dark: bool) {
    let tokens: Vec<&str> = rank.split(" | ").map(str::trim).filter(|s| !s.is_empty()).collect();
    if tokens.is_empty() { ui.text("—").text_sm().muted(); return; }
    let has_non_if = tokens.iter().filter(|t| !t.starts_with("IF ")).count() >= 2;
    let (_, resp) = ui.row().gap(2).items_center().children_with_response(|ui| {
        for chip in tokens.iter().copied().filter(|t| !(has_non_if && t.starts_with("IF "))).take(3) {
            let (bg, border, fg) = rank_chip_colors(chip, is_dark);
            ui.row().px(4).py(1).rounded(4).bg(bg).border(1, border).children(|ui| {
                ui.text(chip).text_size(10).text_color(fg).font_semibold();
            });
        }
    });
    ui.tooltip(&resp, rank.replace(" | ", " · "));
}

/// 渲染 5 级星级评分文本（零堆分配常量查找表）。
fn render_rating_stars(ui: &mut Ui<'_>, rating: u8, palette: &UiPalette) {
    const STARS: [&str; 6] = ["☆☆☆☆☆", "★☆☆☆☆", "★★☆☆☆", "★★★☆☆", "★★★★☆", "★★★★★"];
    let filled = rating.min(5) as usize;
    let color = if filled > 0 { palette.amber_text } else { ui.theme().muted_foreground };
    ui.text(STARS[filled]).text_sm().text_color(color);
}
