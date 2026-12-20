//! 中间筛选栏与文献矩阵虚拟化 8 列表格（支持拖拽列宽、拖拽行归类与 Winc 风格右键菜单）。

use crate::DragPaper;
use crate::center_views::{
    handle_table_keyboard, render_empty_state, render_entity_hits_body, render_row_context_menu,
    render_table_footer,
};
use crate::state::{PaperRowView, UiAction, UiViewState};
use crate::state_types::{LibraryScope, ResultViewMode, StatusFilter};
use crate::theme::UiPalette;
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
            .placeholder("搜索标题、作者、missing:doi、tag:…")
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
        ui.button("全文").icon(IconName::FileSearch).primary().small()
    } else {
        ui.button("全文").icon(IconName::FileSearch).outline().small()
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
        .shadow_sm()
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

/// 渲染回收站恢复/彻底删除栏或常态快捷操作栏。
fn render_context_action_bar(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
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
            ui.text(format_args!("已选：{}", truncate_inline(&paper.title, 28))).text_sm().font_medium();
            ui.spacer();
            if state.scope == LibraryScope::Trash {
                if ui.button("恢复").icon(IconName::Undo).primary().small().clicked() {
                    actions.push(UiAction::RestorePaper(paper.id.clone()));
                }
                if ui.button("彻底删除").icon(IconName::Trash).danger().small().clicked() {
                    actions.push(UiAction::PurgePaper(paper.id));
                }
            } else {
                if ui.button("阅读").icon(IconName::FileOpen).outline().small().clicked() {
                    actions.push(UiAction::OpenPaperReader(paper.id.clone()));
                }
                if ui.button("引用").icon(IconName::Quote).ghost().small().clicked() {
                    state.cite_dialog_open = true;
                }
                if ui.button("详情抽屉").icon(IconName::PanelRight).ghost().small().clicked() {
                    actions.push(UiAction::ToggleDetailDrawer(!state.detail_drawer_open));
                }
                if ui.button("删除").icon(IconName::Trash).ghost().small().clicked() {
                    ui.open_dialog("confirm-delete");
                }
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
        TableColumn::new("PDF").w(44).align(Align::Center),
        TableColumn::new("标题").w_fill().sortable().resizable(),
        TableColumn::new("状态").w(50).sortable(),
        TableColumn::new("作者").w(96).sortable().resizable(),
        TableColumn::new("年份").w(44).align(Align::End).sortable(),
        TableColumn::new("期刊 / 会议").w(104).sortable().resizable(),
        TableColumn::new("分区").w(56).sortable(),
        TableColumn::new("评分").w(58).sortable(),
    ];
    let prev_row = state.selected_row;
    let in_trash = state.scope == LibraryScope::Trash;
    let resp = ui
        .table(&columns, state.visible_papers.len())
        .row_height(32)
        .h_fill()
        .selected(&mut state.selected_row)
        .sort(&mut state.table_sort)
        .show(|row, idx| {
            let paper = &state.visible_papers[idx];
            let row_resp = row.response();
            render_table_row(row, paper, palette, &row_resp, in_trash, actions);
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

/// 填充单行 8 列文献矩阵单元格（并在末格绑定行级拖拽源与 Winc 风格右键菜单）。
fn render_table_row(
    row: &mut cpui::TableRow<'_, '_>,
    p: &PaperRowView,
    palette: &UiPalette,
    row_resp: &cpui::Response,
    in_trash: bool,
    actions: &mut Vec<UiAction>,
) {
    row.cell(|ui| render_pdf_badge(ui, p, palette));
    row.text(&p.title).truncate();
    row.cell(|ui| render_status_pill(ui, &p.status, palette));
    row.text(&p.authors).muted().truncate();
    row.text(p.year.map(|y| y.to_string()).unwrap_or_default()).muted().tabular_nums(true);
    row.text(&p.venue).muted().truncate();
    row.cell(|ui| render_rank_pill(ui, &p.journal_rank, palette));
    row.cell(|ui| {
        render_rating_stars(ui, p.rating, palette);
        ui.drag_source(row_resp, || DragPaper { paper_id: p.id.clone(), title: p.title.clone() });
        render_row_context_menu(ui, row_resp, p, in_trash, actions);
    });
}

/// 渲染 PDF 本地/在线徽标。
fn render_pdf_badge(ui: &mut Ui<'_>, p: &PaperRowView, palette: &UiPalette) {
    if p.has_local_pdf {
        ui.row().px(5).py(1).rounded(999).bg(palette.green_soft).children(|ui| {
            ui.text("PDF").text_sm().text_color(palette.green_text).font_semibold();
        });
    } else if p.has_online_link {
        ui.row().px(5).py(1).rounded(999).bg(palette.accent_soft).children(|ui| {
            ui.text("在线").text_sm().text_color(palette.accent_text);
        });
    } else {
        ui.text("—").text_sm().muted();
    }
}

/// 渲染阅读状态语义药丸（在读/未读）。
fn render_status_pill(ui: &mut Ui<'_>, status: &str, palette: &UiPalette) {
    let reading = status == "reading";
    let (bg, fg, label) = if reading {
        (palette.accent_soft, palette.accent_text, "在读")
    } else {
        (palette.surface_2, ui.theme().muted_foreground, "未读")
    };
    ui.row().px(6).py(1).rounded(999).bg(bg).children(|ui| {
        ui.text(label).text_sm().text_color(fg);
    });
}

/// 渲染期刊分区胶囊。
fn render_rank_pill(ui: &mut Ui<'_>, rank: &str, palette: &UiPalette) {
    if rank.is_empty() {
        ui.text("—").text_sm().muted();
        return;
    }
    ui.row().px(5).py(1).rounded(999).bg(palette.amber_soft).children(|ui| {
        ui.text(rank).text_sm().text_color(palette.amber_text).font_medium();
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
