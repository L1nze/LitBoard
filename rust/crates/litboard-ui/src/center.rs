//! 中间筛选栏与文献矩阵虚拟化 8 列表格（支持拖拽列宽、拖拽行归类与 Winc 风格右键菜单）。

use crate::DragPaper;
use crate::center_views::{
    handle_table_keyboard, render_empty_state, render_entity_hits_body, render_row_context_menu,
    render_table_footer,
};
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::{LibraryScope, ResultViewMode, StatusFilter};
use crate::theme::{UiPalette, rank_chip_colors};
use cpui::{Align, IconName, TableColumn, Ui};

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
        state.search_focused = search_resp.focused();
        if state.search_query != prev {
            actions.push(UiAction::SearchChanged(state.search_query.clone()));
        }
        if ui.button("语法").icon(IconName::Help).icon_only().ghost().small().tooltip("检索语法速查").clicked() {
            state.search_help_open = true;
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
    let border = ui.theme().border;
    ui.column()
        .fill()
        .rounded(11)
        .bg(palette.card_bg)
        .border(1, border)
        .overflow_hidden()
        .children(|ui| {
            render_context_action_bar(ui, state, palette, actions);
            match state.result_view {
                ResultViewMode::Papers => render_papers_body(ui, state, palette, actions),
                _ => render_entity_hits_body(ui, state, palette, actions),
            }
            render_table_footer(ui, state, palette);
        });
}

/// 仅在回收站视图渲染恢复/彻底删除栏；常态选中单篇不插入或覆盖表头上方区域。
fn render_context_action_bar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if state.scope != LibraryScope::Trash {
        return;
    }
    let Some(paper) = state.selected_paper().cloned() else { return };
    let border = ui.theme().border;
    ui.row()
        .w_fill()
        .px(10)
        .py(5)
        .gap(6)
        .items_center()
        .bg(palette.surface_2)
        .border(1, border)
        .children(|ui| {
            ui.text(format_args!("回收站已选：{}", truncate_inline(&paper.title, 28))).text_sm().font_medium();
            ui.spacer();
            if ui.button("恢复").icon(IconName::Undo).primary().small().clicked() {
                actions.push(UiAction::RestorePaper(paper.id.clone()));
            }
            if ui.button("彻底删除").icon(IconName::Trash).danger().small().clicked() {
                actions.push(UiAction::PurgePaper(paper.id));
            }
        });
}

/// 渲染虚拟化可排序可调列宽的文献表格（每行支持拖拽到文件夹与右键上下文菜单）。
fn render_papers_body(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if state.visible_papers.is_empty() {
        render_empty_state(ui, state, palette, actions);
        return;
    }
    handle_table_keyboard(ui, state, actions);
    let columns = [
        TableColumn::new("PDF").w(38).align(Align::Center),
        TableColumn::new("标题").w_fill().sortable().resizable(),
        TableColumn::new("状态").w(54).sortable(),
        TableColumn::new("作者").w(96).sortable().resizable(),
        TableColumn::new("年份").w(44).align(Align::End).sortable(),
        TableColumn::new("期刊 / 会议").w(108).sortable().resizable(),
        TableColumn::new("分区").w(60).sortable(),
        TableColumn::new("评分").w(58).sortable(),
    ];
    let prev_row = state.selected_row;
    let in_trash = state.scope == LibraryScope::Trash;
    let is_dark = state.theme_preset.is_dark();
    let resp = ui
        .table(&columns, state.visible_papers.len())
        .row_height(30)
        .h_fill()
        .selected(&mut state.selected_row)
        .sort(&mut state.table_sort)
        .show(|row, idx| {
            let paper = &state.visible_papers[idx];
            let row_resp = row.response();
            let is_alt = idx % 2 == 1 && prev_row != Some(idx);
            render_table_row(row, paper, palette, &row_resp, (is_alt, in_trash, is_dark), actions);
        });
    if state.selected_row != prev_row {
        state.detail_editing = false;
        actions.push(UiAction::SelectPaper(state.selected_paper().map(|p| p.id.clone())));
    }
    if let Some(idx) = resp.activated()
        && let Some(paper) = state.visible_papers.get(idx)
    {
        actions.push(UiAction::OpenPaperReader(paper.id.clone()));
    }
}

/// 填充单行 8 列文献矩阵单元格（对齐发布版 30px 紧凑斑马纹、图标状态与语义分区）。
fn render_table_row(
    row: &mut cpui::TableRow<'_, '_>,
    p: &PaperRowView,
    palette: &UiPalette,
    row_resp: &cpui::Response,
    flags: (bool, bool, bool),
    actions: &mut Vec<UiAction>,
) {
    let (is_alt, in_trash, is_dark) = flags;
    let stripe_w = row_resp.rect().w.max(960.0);
    row.cell(|ui| {
        ui.row().w_fill().h(30).center().children(|ui| {
            if is_alt {
                ui.column().absolute().left(-12).top(0).w(stripe_w).h(30).bg(palette.row_alt);
            }
            render_pdf_badge(ui, p, palette);
        });
    });
    row.text(&p.title).truncate();
    row.cell(|ui| render_status_dot(ui, &p.status, palette));
    row.text(&p.authors).muted().truncate();
    row.text(p.year.map(|y| y.to_string()).unwrap_or_default()).muted().tabular_nums(true);
    row.text(&p.venue).muted().truncate();
    row.cell(|ui| render_rank_pill(ui, &p.journal_rank, is_dark));
    row.cell(|ui| {
        render_rating_stars(ui, p.rating, palette);
        ui.drag_source(row_resp, || DragPaper { paper_id: p.id.clone(), title: p.title.clone() });
        render_row_context_menu(ui, row_resp, p, in_trash, actions);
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

/// 渲染期刊分区语义胶囊（严格对齐发布版 `.rank-chip` 分级色彩）。
fn render_rank_pill(ui: &mut Ui<'_>, rank: &str, is_dark: bool) {
    if rank.is_empty() {
        ui.text("—").text_sm().muted();
        return;
    }
    let (bg, border, fg) = rank_chip_colors(rank, is_dark);
    ui.row().px(6).py(1).rounded(6).bg(bg).border(1, border).children(|ui| {
        ui.text(rank).text_size(11).text_color(fg).font_semibold();
    });
}

/// 渲染 5 级星级评分文本。
fn render_rating_stars(ui: &mut Ui<'_>, rating: u8, palette: &UiPalette) {
    let filled = rating.min(5) as usize;
    let stars = format!("{}{}", "★".repeat(filled), "☆".repeat(5 - filled));
    let color = if filled > 0 { palette.amber_text } else { ui.theme().muted_foreground };
    ui.text(stars).text_sm().text_color(color);
}

/// 截断行内标题摘要避免撑宽操作栏。
fn truncate_inline(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}
