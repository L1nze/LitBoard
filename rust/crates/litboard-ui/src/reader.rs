//! 顶层 PDF / EPUB 阅读标签页预览视图（消费 `litboard-reader-pdf` / `litboard-reader-epub` 投影）。

use crate::state::{UiAction, UiViewState};
use crate::state_types::ReaderTabView;
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染当前激活的阅读标签页主区域（工具栏、大纲目录与阅读纸面）。
pub(crate) fn render_reader_view(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let Some(active_id) = state.active_tab_id.clone() else { return };
    let Some(pos) = state.reader_tabs.iter().position(|t| t.id == active_id) else { return };
    let mut tab = state.reader_tabs[pos].clone();
    let mut search_changed = false;
    ui.column().fill().p(10).gap(8).bg(palette.page_bg).children(|ui| {
        search_changed = render_reader_toolbar(ui, &mut tab, palette, actions);
        ui.row().fill().gap(8).children(|ui| {
            render_outline_pane(ui, &tab, palette);
            render_page_sheet(ui, &tab, palette);
        });
    });
    state.reader_tabs[pos].search_query = tab.search_query.clone();
    if search_changed {
        actions.push(UiAction::ReaderSearch(tab.id, tab.search_query));
    }
}

/// 渲染阅读器顶部翻页、文内检索与返回按钮条。
fn render_reader_toolbar(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) -> bool {
    let border = ui.theme().border;
    let mut changed = false;
    ui.row()
        .w_fill()
        .px(12)
        .py(6)
        .gap(8)
        .items_center()
        .rounded(9)
        .bg(palette.card_bg)
        .border(1, border)
        .children(|ui| {
            ui.row().px(6).py(2).rounded(999).bg(palette.green_soft).children(|ui| {
                ui.text(&tab.kind).text_sm().text_color(palette.green_text).font_semibold();
            });
            ui.text(&tab.title).font_semibold().truncate();
            ui.spacer();
            if ui.button("上一页").icon(IconName::ChevronLeft).outline().small().disabled(tab.page_index == 0).clicked() {
                actions.push(UiAction::ReaderPrevPage(tab.id.clone()));
            }
            ui.text(format_args!("第 {} / {} 页", tab.page_index + 1, tab.page_count.max(1)))
                .text_sm()
                .tabular_nums(true);
            if ui
                .button("下一页")
                .icon(IconName::ChevronRight)
                .outline()
                .small()
                .disabled(tab.page_index + 1 >= tab.page_count.max(1))
                .clicked()
            {
                actions.push(UiAction::ReaderNextPage(tab.id.clone()));
            }
            let prev = tab.search_query.clone();
            ui.text_input(&mut tab.search_query).placeholder("文内检索…").w(140).small();
            changed = tab.search_query != prev;
            if ui.button("返回文献库").ghost().small().clicked() {
                actions.push(UiAction::SelectTab(None));
            }
        });
    changed
}

/// 渲染左侧章节大纲与文内命中侧栏。
fn render_outline_pane(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette) {
    let border = ui.theme().border;
    ui.column()
        .w(200)
        .h_fill()
        .p(10)
        .gap(8)
        .rounded(10)
        .bg(palette.card_bg)
        .border(1, border)
        .children(|ui| {
            ui.text("文档大纲").text_sm().font_semibold().muted();
            ui.scroll().fill().gap(4).children(|ui| {
                if tab.outline.is_empty() {
                    ui.text("未检测到章节目录").text_sm().muted();
                } else {
                    for item in &tab.outline {
                        ui.text(item).text_sm().truncate();
                    }
                }
                if !tab.search_hits.is_empty() {
                    ui.separator();
                    ui.text(format_args!("命中 ({})", tab.search_hits.len())).text_sm().font_semibold().text_color(palette.accent_text);
                    for hit in tab.search_hits.iter().take(6) {
                        ui.text(hit).text_sm().muted();
                    }
                }
            });
        });
}

/// 渲染居中的学术阅读纸面正文区域。
fn render_page_sheet(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette) {
    let border = ui.theme().border;
    ui.scroll().fill().p(12).children(|ui| {
        ui.column()
            .w_fill()
            .p(20)
            .gap(12)
            .rounded(11)
            .bg(palette.card_bg)
            .border(1, border)
            .children(|ui| {
                ui.heading(&tab.title);
                ui.text(format_args!("{} 阅读预览 · 第 {} / {} 页", tab.kind, tab.page_index + 1, tab.page_count.max(1)))
                    .text_sm()
                    .muted();
                ui.separator();
                ui.text(&tab.page_text);
            });
    });
}
