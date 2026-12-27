//! 顶层交互式 PDF / EPUB 阅读标签页：连续多页垂直滚动、两段式平滑缩放、Shift+滚轮横移与悬浮划词弹层。

#[path = "reader_canvas.rs"]
mod reader_canvas;
#[path = "reader_popover.rs"]
mod reader_popover;
#[path = "reader_banners.rs"]
mod reader_banners;
#[path = "reader_panes.rs"]
mod reader_panes;
#[path = "reader_scroll.rs"]
mod reader_scroll;
#[path = "reader_viewport.rs"]
mod reader_viewport;
#[path = "reader_toolbar.rs"]
mod reader_toolbar;
#[path = "reader_swatches.rs"]
pub(super) mod reader_swatches;
pub(crate) use reader_panes::render_focused_panel;

use crate::reader_sidebar::{OutlineNodeView, render_reader_left_sidebar};
use crate::reader_types::{ReaderAction, ReaderTabView};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, Key, Rect, Shortcut, Ui};
use reader_canvas::{build_page_rows, render_continuous_rows};
use std::time::Duration;

/// 渲染指定窗格的阅读标签页。
pub(crate) fn render_reader_view(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, id: &str, (pane, focused): (u64, bool)) {
    let Some(pos) = state.reader_tabs.iter().position(|t| t.id == id) else { return };
    if state.reader_tabs[pos].kind == "EPUB" {
        crate::epub_reader::layout::render_active_epub(ui, state, pos, palette, actions, (pane, focused));
        return;
    }
    if state.reader_tabs[pos].page_count == 0 { ui.text(palette.t("正在打开 PDF…", "Opening PDF…")); return; }
    render_pdf_view(ui, state, palette, actions, pos, focused);
}

/// 同步工具栏与当前标签查找状态。
fn render_pdf_view(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, pos: usize, focused: bool) {
    let mut tab = state.reader_tabs[pos].clone();
    if !tab.settings_synced {
        tab.settings_synced = true;
        actions.push(UiAction::Reader(ReaderAction::SyncSettings { tab_id: tab.id.clone() }));
    }
    tab.pdf_input_focused = false;
    let focus_search = focused && ui.shortcut_pressed(Shortcut::command('f'));
    let toolbar_focused = ui.column().fill().px(6).gap(6).overflow_hidden().children(|ui| {
        let toolbar_focused = reader_toolbar::render(ui, &mut tab, palette, actions, focus_search);
        crate::reader_sidebar::render_reader_find_strip(ui, state, &mut tab, palette, actions, focus_search, focused);
        reader_banners::render_banners(ui, &tab, palette, actions);
        // 扫描提示出现时保留同一画布滚动状态。
        reader_panes::render(ui, state, &mut tab, palette, actions);
        toolbar_focused
    });
    state.reader_workbench.inline_text_focused |= toolbar_focused || tab.pdf_input_focused;
    if tab.search_query != tab.find.query { actions.push(UiAction::Reader(ReaderAction::SearchInPage { tab_id: tab.id.clone(), query: tab.search_query.clone() })); }
    tab.invalidate_stale_translation();
    state.reader_tabs[pos] = tab;
}

/// 在两侧输入框处理焦点后分发阅读键。
pub(crate) fn handle_active_shortcuts(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    if state.reader_workbench.inline_text_focused || state.agent.editor_focused || state.detail_editing
        || crate::shortcuts_handler::dialog_open(ui, state) {
        return;
    }
    let Some(id) = state.active_tab_id.as_deref() else { return };
    if let Some(tab) = state.reader_tabs.iter_mut().find(|tab| tab.id == id && tab.kind != "EPUB") {
        handle_reader_shortcuts(ui, tab, actions);
    } else if let Some(book) = state.reader_workbench.epub_views.get(id) {
        let mut reader_actions = Vec::new();
        crate::epub_reader::layout::shortcuts(ui, book, false, &mut reader_actions);
        actions.extend(reader_actions.into_iter().map(|action| UiAction::Epub { tab_id: id.to_owned(), action }));
    }
}

/// 渲染左侧页面缩略图网格与结构化可点击文档大纲导航栏。
fn render_outline_pane(ui: &mut Ui<'_>, state: &UiViewState, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let thumbs = state.reader_workbench.sidebar_thumbs.get(&tab.id).cloned().unwrap_or_default();
    let outline = state.reader_workbench.sidebar_outline.get(&tab.id).cloned().unwrap_or_else(|| {
        tab.outline.iter().map(|t| OutlineNodeView { title: t.clone(), page_index: None, depth: 0 }).collect()
    });
    render_reader_left_sidebar(ui, &tab.id, &mut tab.pdf_outline_tab, tab.page_index, &thumbs, &outline, palette, actions);
}

/// 处理阅读器快捷键（缩放走 0ms 预览、翻页平滑滚动、Esc 优先关闭悬浮划词弹层）。
fn handle_reader_shortcuts(ui: &mut Ui<'_>, tab: &mut ReaderTabView, actions: &mut Vec<UiAction>) {
    let (id, cur, total) = (tab.id.clone(), tab.page_index, tab.page_count.max(1));
    if ui.shortcut_pressed(Shortcut::command('=')) || ui.shortcut_pressed(Shortcut::command('+')) || ui.shortcut_pressed(Shortcut::new('=')) || ui.shortcut_pressed(Shortcut::new('+')) {
        apply_zoom_preview(ui, tab, (tab.zoom_pct + 20).min(300));
    } else if ui.shortcut_pressed(Shortcut::command('-')) || ui.shortcut_pressed(Shortcut::new('-')) {
        apply_zoom_preview(ui, tab, tab.zoom_pct.saturating_sub(20).max(50));
    } else if ui.shortcut_pressed(Shortcut::command('0')) || ui.shortcut_pressed(Shortcut::new('0')) {
        actions.push(UiAction::Reader(ReaderAction::FitWidth { tab_id: id }));
    } else if !ui.input().command && (ui.key_pressed(Key::Right) || ui.key_pressed(Key::PageDown)) && cur + 1 < total {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: id, page_1based: cur + 2 }));
    } else if !ui.input().command && (ui.key_pressed(Key::Left) || ui.key_pressed(Key::PageUp)) && cur > 0 {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: id, page_1based: cur }));
    } else if ui.key_pressed(Key::Escape) {
        if tab.popover.open { reader_popover::dismiss_popover(tab); }
        else if !tab.search_query.is_empty() { tab.search_query.clear(); }
    }
}

/// 预览缩放并登记高清定稿时间。
fn apply_zoom_preview(ui: &mut Ui<'_>, tab: &mut ReaderTabView, next: u16) {
    let clamped = next.clamp(50, 300);
    if clamped == tab.zoom_pct { return; }
    tab.reflow_pdf(clamped, tab.rotation_deg, tab.spread_two_page);
    (tab.fit_width_applied, tab.zoom_dirty_at) = (true, Some(ui.elapsed().as_secs_f64()));
    ui.request_repaint_after(Duration::from_millis(32));
}

/// 展示连续页面，缺图时保留画布占位。
fn render_page_canvas_or_text(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (border, paper_bg) = (ui.theme().border, Color::hex(tab.paper_theme.paper_bg_hex()));
    let (rows, max_row_w) = build_page_rows(tab);
    let (mut visible_pages, mut missing_pages, mut scroll_resp_opt) = (Vec::new(), Vec::new(), None);
    let est_host = reader_viewport::estimate(ui, tab);
    let (_, host_resp) = ui.column().fill().rounded(12).bg(palette.glass_sidebar).border(1, palette.glass_rim).overflow_hidden().children_with_response(|ui| {
        let (_, sr) = ui.scroll().both_axes().fill().children_with_response(|ui| {
            if tab.bitmap_mode {
                render_continuous_rows(ui, tab, &rows, max_row_w, est_host, paper_bg, palette, &mut visible_pages, &mut missing_pages, actions);
            } else {
                render_text_selection_sheet(ui, tab, palette, border);
            }
        });
        scroll_resp_opt = Some(sr);
        let live_host = Rect::new(0.0, 0.0, f32::from(tab.viewport_w_px), f32::from(tab.viewport_h_px));
        reader_popover::render_selection_popover(ui, tab, live_host, palette, actions);
    });
    if let Some(scroll_resp) = scroll_resp_opt {
        reader_viewport::sync_input(ui, tab, &host_resp, &scroll_resp, actions);
        reader_scroll::sync_pdf_scroll(ui, tab, host_resp.rect(), &scroll_resp, &rows, actions);
        reader_scroll::settle_pdf_scroll(ui, tab, actions);
        reader_viewport::settle_zoom(ui, tab, &visible_pages, &missing_pages, actions);
    }
}

/// 渲染可选择文字的纯文本页。
fn render_text_selection_sheet(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, border: Color) {
    let lines: Vec<String> = tab.page_text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    ui.column().w_fill().p(18).gap(10).rounded(11).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.heading(&tab.title);
        let page = tab.page_index + 1;
        let total = tab.page_count.max(1);
        let kind = &tab.kind;
        let hint = if palette.language == crate::UiLanguage::EnUs {
            format!("{kind} text view · Page {page} / {total} (Select a paragraph to annotate or translate)")
        } else {
            format!("{kind} 纯文本选词 · 第 {page} / {total} 页（点击任意段落即可批注或翻译）")
        };
        ui.text(hint).text_sm().muted();
        ui.separator();
        if lines.is_empty() { ui.text(palette.t("本页暂无文本层，可点击上方「OCR」识别正文。", "No text layer on this page. Use OCR to recognize the text.")).muted(); }
        else {
            for line in &lines {
                let (_, resp) = ui.row().w_fill().px(8).py(5).rounded(6).hover(|s| s.bg(palette.accent_soft)).children_with_response(|ui| { ui.text(line); });
                if resp.clicked() {
                    tab.invalidate_translation();
                    tab.excerpt_text = line.clone();
                    tab.selection_page_index = tab.page_index;
                }
            }
        }
    });
}
