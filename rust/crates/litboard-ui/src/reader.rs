//! 顶层交互式 PDF / EPUB 阅读标签页：连续多页垂直滚动、两段式平滑缩放、Shift+滚轮横移与悬浮划词弹层。

#[path = "reader_canvas.rs"]
mod reader_canvas;
#[path = "reader_popover.rs"]
mod reader_popover;

use crate::reader_panel::render_reader_workbench_with_notes;
use crate::reader_sidebar::{OutlineNodeView, render_reader_left_sidebar};
use crate::reader_types::{ReaderAction, ReaderTabView, ReaderToolMode};
use crate::right_panel::render_detail_panel;
use crate::right_panels_extra::render_ai_panel;
use crate::state::{UiAction, UiViewState};
use crate::state_types::RightPanelTab;
use crate::theme::UiPalette;
use cpui::{Color, IconName, Key, Rect, Shortcut, Ui};
use reader_canvas::{ReaderPageRow, build_page_rows, render_continuous_rows};
use std::time::Duration;

const ZOOM_SETTLE_SECS: f64 = 0.100;

/// 渲染当前激活的阅读标签页。
pub(crate) fn render_reader_view(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if crate::reader_sidebar::reader_jobs_running(state) {
        ui.request_repaint_after(Duration::from_millis(120));
        actions.push(UiAction::Reader(ReaderAction::PollReaderJobs));
    }
    let Some(active_id) = state.active_tab_id.clone() else { return };
    let Some(pos) = state.reader_tabs.iter().position(|t| t.id == active_id) else { return };
    if state.reader_tabs[pos].kind == "EPUB" && let Some(epub) = state.reader_workbench.epub_views.get_mut(&active_id) {
        for act in crate::epub_reader::render_epub_view(ui, epub, palette) {
            actions.push(UiAction::Epub { tab_id: active_id.clone(), action: act });
        }
        return;
    }
    if state.reader_tabs[pos].page_count == 0 { ui.text(palette.t("正在打开 PDF…", "Opening PDF…")); return; }
    render_pdf_view(ui, state, palette, actions, pos);
}

/// 同步工具栏与当前标签查找状态。
fn render_pdf_view(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, pos: usize) {
    let mut tab = state.reader_tabs[pos].clone();
    if !tab.settings_synced {
        tab.settings_synced = true;
        actions.push(UiAction::Reader(ReaderAction::SyncSettings { tab_id: tab.id.clone() }));
    }
    let mut toolbar_focused = false;
    let focus_search = ui.shortcut_pressed(Shortcut::command('f'));
    ui.column().fill().px(6).gap(6).overflow_hidden().children(|ui| {
        render_reader_toolbar(ui, &mut tab, palette, actions, focus_search, &mut toolbar_focused);
        crate::reader_sidebar::render_reader_find_strip(ui, state, &mut tab, palette, actions, focus_search);
        render_banners(ui, &tab, palette, actions);
        ui.row().fill().overflow_hidden().children(|ui| {
            if state.left_sidebar_collapsed {
                render_reader_center_and_right(ui, state, &mut tab, palette, actions);
            } else {
                let mut left_w = state.left_sidebar_width;
                ui.resizable(&mut left_w).min(168).max(320)
                    .first(|ui| render_outline_pane(ui, state, &tab, palette, actions))
                    .second(|ui| render_reader_center_and_right(ui, state, &mut tab, palette, actions));
                state.left_sidebar_width = left_w;
            }
        });
    });
    if !toolbar_focused { handle_reader_shortcuts(ui, &mut tab, actions); }
    if tab.search_query != tab.find.query { actions.push(UiAction::Reader(ReaderAction::SearchInPage { tab_id: tab.id.clone(), query: tab.search_query.clone() })); }
    state.reader_tabs[pos] = tab;
}

/// 渲染阅读器中间连续页画布与右侧可拖拽多面板（工作台 / AI 助手 / 文献详情）。
fn render_reader_center_and_right(ui: &mut Ui<'_>, state: &mut UiViewState, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if state.right_sidebar_collapsed { render_page_canvas_or_text(ui, tab, palette, actions); return; }
    let mut right_w = state.right_sidebar_width;
    ui.resizable(&mut right_w).size_second().min(256).max(460)
        .first(|ui| render_page_canvas_or_text(ui, tab, palette, actions))
        .second(|ui| ui.column().fill().rounded(12).bg(palette.glass_panel).border(1, palette.glass_rim).overflow_hidden().children(|ui| match state.right_panel {
            RightPanelTab::AnnotationsNotes => render_reader_workbench_with_notes(ui, state, tab, palette, actions),
            RightPanelTab::AiAssistant => render_ai_panel(ui, state, palette, actions),
            RightPanelTab::Detail => render_detail_panel(ui, state, palette, actions),
        }));
    state.right_sidebar_width = right_w;
}

/// 渲染阅读提示。
fn render_banners(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if let Some(notice) = &tab.pdfium_notice {
        ui.row().w_fill().px(10).py(5).gap(6).items_center().rounded(8).bg(palette.amber_soft).children(|ui| {
            ui.icon(IconName::Warning).size(14).text_color(palette.amber_text);
            ui.text(notice).text_sm().text_color(palette.amber_text);
        });
    }
    if !tab.is_scanned_no_text || tab.ocr_banner_dismissed || tab.ocr_running { return; }
    let border = ui.theme().border;
    ui.row().w_fill().px(10).py(6).gap(8).items_center().rounded(9).bg(palette.amber_soft).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(14).text_color(palette.amber_text);
        ui.text(palette.t("本文档缺少文本层（疑似扫描件），划词与全文检索需先识别", "Run OCR to select or search text in this scan.")).text_sm().text_color(palette.amber_text);
        ui.spacer();
        if ui.button(palette.t("OCR 本页", "OCR page")).outline().small().clicked() { actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: false })); }
        if ui.button(palette.t("OCR 全文", "OCR all")).primary().small().clicked() { actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: true })); }
        if ui.button(palette.t("× 关闭", "Dismiss")).ghost().small().clicked() { actions.push(UiAction::Reader(ReaderAction::DismissOcrBanner { tab_id: tab.id.clone() })); }
    });
}

/// 渲染阅读工具栏。
fn render_reader_toolbar(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>, focus_search: bool, toolbar_focused: &mut bool) {
    ui.row().w_fill().px(8).py(6).gap(4).items_center().rounded(10).bg(palette.glass_panel).border(1, palette.glass_rim).children(|ui| {
        ui.row().px(6).py(2).rounded(999).bg(palette.green_soft).children(|ui| { ui.text(&tab.kind).text_sm().text_color(palette.green_text).font_semibold(); });
        render_zoom_and_page_controls(ui, palette, tab, actions, toolbar_focused);
        ui.vertical_separator(); render_tool_and_view_controls(ui, tab, palette, actions);
        ui.vertical_separator(); render_layout_and_external_controls(ui, palette, tab, actions);
        ui.spacer();
        let sr = ui.text_input(&mut tab.search_query).icon(IconName::Search).placeholder(palette.t("文内检索…", "Find…")).w(124).small().response();
        if focus_search { ui.focus(&sr); }
        if sr.focused() { *toolbar_focused = true; }
        if ui.button(palette.t("返回库", "Library")).ghost().small().tooltip(palette.t("返回文献库主视图", "Return to library")).clicked() { actions.push(UiAction::SelectTab(None)); }
    });
}

/// 渲染缩放与翻页控件。
fn render_zoom_and_page_controls(ui: &mut Ui<'_>, palette: &UiPalette, tab: &mut ReaderTabView, actions: &mut Vec<UiAction>, toolbar_focused: &mut bool) {
    if ui.button(palette.t("缩小", "Zoom out")).icon(IconName::ZoomOut).icon_only().ghost().small().disabled(tab.zoom_pct <= 50).tooltip("缩小画面 (- / Ctrl+滚轮)").clicked() { apply_zoom_preview(ui, tab, tab.zoom_pct.saturating_sub(20).max(50)); }
    if ui.button(format!("{}%", tab.zoom_pct)).ghost().small().tooltip("适合当前窗口宽度 (0 / Ctrl+0)").clicked() { actions.push(UiAction::Reader(ReaderAction::FitWidth { tab_id: tab.id.clone() })); }
    if ui.button(palette.t("放大", "Zoom in")).icon(IconName::ZoomIn).icon_only().ghost().small().disabled(tab.zoom_pct >= 300).tooltip("放大画面 (+ / Ctrl+滚轮)").clicked() { apply_zoom_preview(ui, tab, (tab.zoom_pct + 20).min(300)); }
    if ui.button(palette.t("适合宽度", "Fit width")).ghost().small().tooltip("贴合当前中间阅读区宽度 (0)").clicked() { actions.push(UiAction::Reader(ReaderAction::FitWidth { tab_id: tab.id.clone() })); }
    ui.vertical_separator();
    if ui.button(palette.t("上页", "Previous")).icon(IconName::ChevronLeft).icon_only().outline().small().disabled(tab.page_index == 0).tooltip("上一页 (← / PageUp)").clicked() { actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: tab.page_index })); }
    let jr = ui.text_input(&mut tab.page_jump_input).w(36).small().response();
    if jr.focused() { *toolbar_focused = true; }
    ui.text(format_args!("/ {}", tab.page_count.max(1))).text_sm().muted().tabular_nums(true).truncate();
    if (jr.submitted() || ui.button(palette.t("跳", "Go")).ghost().small().clicked()) && let Ok(page) = tab.page_jump_input.trim().parse::<usize>() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: page }));
    }
    if ui.button(palette.t("下页", "Next")).icon(IconName::ChevronRight).icon_only().outline().small().disabled(tab.page_index + 1 >= tab.page_count.max(1)).tooltip("下一页 (→ / PageDown)").clicked() { actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: tab.page_index + 2 })); }
}

/// 渲染选区及视图控件。
fn render_tool_and_view_controls(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let mut tool = usize::from(tab.tool_mode == ReaderToolMode::FormulaCrop);
    if ui.segmented(&mut tool).small().children(|g| { g.item(0, palette.t("划词选字", "Select")); g.item(1, palette.t("框选识公式", "Formula")); }) {
        tab.tool_mode = if tool == 1 { ReaderToolMode::FormulaCrop } else { ReaderToolMode::TextSelect };
        (tab.drag_page_index, tab.drag_anchor_norm, tab.drag_current_norm) = (None, None, None);
    }
    let mut mode = usize::from(!tab.bitmap_mode);
    if ui.segmented(&mut mode).small().children(|g| { g.item(0, palette.t("图文", "Layout")); g.item(1, palette.t("纯文本", "Text")); }) {
        actions.push(UiAction::Reader(ReaderAction::ToggleViewMode { tab_id: tab.id.clone(), bitmap_mode: mode == 0 }));
    }
    if tab.ocr_running {
        ui.row().px(6).py(2).rounded(999).bg(palette.amber_soft).children(|ui| { ui.text(format_args!("OCR {}%", tab.ocr_progress_pct)).text_sm().text_color(palette.amber_text); });
        if ui.button(palette.t("取消", "Cancel")).danger().small().clicked() { actions.push(UiAction::Reader(ReaderAction::CancelOcr { tab_id: tab.id.clone() })); }
    } else if ui.button("OCR").icon(IconName::Sparkle).outline().small().tooltip("识别当前页并写入全文检索").clicked() {
        actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: false }));
    }
}

/// 渲染旋转、纸色和外部打开按钮。
fn render_layout_and_external_controls(ui: &mut Ui<'_>, palette: &UiPalette, tab: &ReaderTabView, actions: &mut Vec<UiAction>) {
    if ui.button(palette.t("旋转", "Rotate")).icon(IconName::Refresh).icon_only().ghost().small().tooltip("顺时针旋转 90°").clicked() { actions.push(UiAction::Reader(ReaderAction::RotateClockwise { tab_id: tab.id.clone() })); }
    use crate::reader_types::ReaderPaperTheme::*;
    let theme = palette.t(tab.paper_theme.label(), match tab.paper_theme { Original => "Original", Sepia => "Sepia", NightInvert => "Night" });
    if ui.button(theme).ghost().small().tooltip(palette.t("切换阅读底色", "Change paper theme")).clicked() { actions.push(UiAction::Reader(ReaderAction::CyclePaperTheme { tab_id: tab.id.clone() })); }
    let spread_label = if tab.spread_two_page { palette.t("双页", "Spread") } else { palette.t("单页", "Single") };
    let spread_btn = if tab.spread_two_page { ui.button(spread_label).icon(IconName::Layers).primary().small() } else { ui.button(spread_label).icon(IconName::Layers).ghost().small() };
    if spread_btn.tooltip("切换单页 / 双页并排").clicked() { actions.push(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: tab.id.clone() })); }
    if ui.button(palette.t("外部打开", "Open externally")).icon(IconName::ExternalLink).icon_only().ghost().small().tooltip("用系统默认程序打开当前文件").clicked() { actions.push(UiAction::Reader(ReaderAction::OpenExternalReader { tab_id: tab.id.clone() })); }
}

/// 渲染左侧页面缩略图网格与结构化可点击文档大纲导航栏。
fn render_outline_pane(ui: &mut Ui<'_>, state: &mut UiViewState, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let thumbs = state.reader_workbench.sidebar_thumbs.get(&tab.id).cloned().unwrap_or_default();
    let outline = state.reader_workbench.sidebar_outline.get(&tab.id).cloned().unwrap_or_else(|| {
        tab.outline.iter().map(|t| OutlineNodeView { title: t.clone(), page_index: None, depth: 0 }).collect()
    });
    render_reader_left_sidebar(ui, &tab.id, &mut state.reader_workbench.sidebar_tab, tab.page_index, &thumbs, &outline, palette, actions);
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
    } else if (ui.key_pressed(Key::Right) || ui.key_pressed(Key::PageDown)) && cur + 1 < total {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: id, page_1based: cur + 2 }));
    } else if (ui.key_pressed(Key::Left) || ui.key_pressed(Key::PageUp)) && cur > 0 {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: id, page_1based: cur }));
    } else if ui.key_pressed(Key::Escape) {
        if tab.popover.open { reader_popover::dismiss_popover(tab); }
        else if !tab.search_query.is_empty() { tab.search_query.clear(); }
    }
}

/// 阶段 1（0ms 缩放预览）：立即更新逻辑缩放并登记防抖定稿时间戳，不阻塞光栅化。
fn apply_zoom_preview(ui: &mut Ui<'_>, tab: &mut ReaderTabView, next: u16) {
    let clamped = next.clamp(50, 300);
    if clamped == tab.zoom_pct { return; }
    (tab.zoom_pct, tab.fit_width_applied, tab.zoom_dirty_at) = (clamped, true, Some(ui.elapsed().as_secs_f64()));
    ui.request_repaint_after(Duration::from_millis(32));
}

/// 展示连续页面，缺图时保留画布占位。
fn render_page_canvas_or_text(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (border, paper_bg) = (ui.theme().border, Color::hex(tab.paper_theme.paper_bg_hex()));
    let (rows, max_row_w) = build_page_rows(tab);
    let (mut visible_pages, mut missing_pages, mut scroll_resp_opt) = (Vec::new(), Vec::new(), None);
    let est_host = Rect::new(tab.viewport_origin[0], tab.viewport_origin[1], f32::from(tab.viewport_w_px).max(600.0), f32::from(tab.viewport_h_px).max(500.0));
    let (_, host_resp) = ui.column().fill().rounded(12).bg(palette.glass_sidebar).border(1, palette.glass_rim).overflow_hidden().children_with_response(|ui| {
        let (_, sr) = ui.scroll().both_axes().fill().children_with_response(|ui| {
            if tab.bitmap_mode {
                render_continuous_rows(ui, tab, &rows, max_row_w, est_host, paper_bg, border, &mut visible_pages, &mut missing_pages, actions);
            } else {
                render_text_selection_sheet(ui, tab, palette, border);
            }
        });
        scroll_resp_opt = Some(sr);
        let live_host = Rect::new(0.0, 0.0, f32::from(tab.viewport_w_px), f32::from(tab.viewport_h_px));
        reader_popover::render_selection_popover(ui, tab, live_host, palette, actions);
    });
    if let Some(scroll_resp) = scroll_resp_opt {
        sync_viewport_and_input(ui, tab, &host_resp, &scroll_resp, actions);
        sync_scroll_and_zoom_settle(ui, tab, host_resp.rect(), &scroll_resp, &rows, &visible_pages, &missing_pages, actions);
    }
}

/// 同步视口几何、屏幕 DPR，并处理 `Shift+滚轮` 横移与 `Ctrl+滚轮`/捏合 0ms 缩放预览。
fn sync_viewport_and_input(ui: &mut Ui<'_>, tab: &mut ReaderTabView, host_resp: &cpui::Response, scroll_resp: &cpui::Response, actions: &mut Vec<UiAction>) {
    let rect = host_resp.rect();
    let (vp_w, vp_h) = (rect.w.round().clamp(0.0, u16::MAX as f32) as u16, rect.h.round().clamp(0.0, u16::MAX as f32) as u16);
    if vp_h >= 80 { (tab.viewport_h_px, tab.viewport_origin) = (vp_h, [rect.x, rect.y]); }
    let scale_x100 = (ui.scale_factor() * 100.0).round().clamp(100.0, 250.0) as u16;
    let vp_changed = vp_w >= 200 && (i32::from(vp_w) - i32::from(tab.viewport_w_px)).abs() >= 12;
    if vp_w >= 200 && tab.zoom_dirty_at.is_none() && (!tab.fit_width_applied || tab.render_dpr_x100 != scale_x100 || vp_changed) {
        actions.push(UiAction::Reader(ReaderAction::SyncViewport { tab_id: tab.id.clone(), viewport_w_px: vp_w, scale_x100 }));
    }
    let hovered = ui.pointer().is_some_and(|(px, py)| px >= rect.x && px <= rect.x + rect.w && py >= rect.y && py <= rect.y + rect.h);
    let (shift, cmd, dy, dx) = { let i = ui.input(); (i.shift, i.command, i.scroll, i.scroll_x) };
    if hovered && shift && !cmd && dy.abs() > dx.abs() && dy.abs() > 0.1 {
        ui.set_scroll_offset_x(scroll_resp, (ui.scroll_offset_x(scroll_resp) + dy).max(0.0));
        ui.set_scroll_offset(scroll_resp, (ui.scroll_offset(scroll_resp) - dy).max(0.0));
    }
    if let Some(pinch) = ui.pinch_on(host_resp) {
        let next = if pinch.factor > 1.005 { ((f32::from(tab.zoom_pct) * pinch.factor).round() as u16).max(tab.zoom_pct + 10).min(300) }
        else if pinch.factor < 0.995 { ((f32::from(tab.zoom_pct) * pinch.factor).round() as u16).min(tab.zoom_pct.saturating_sub(10)).max(50) }
        else { tab.zoom_pct };
        apply_zoom_preview(ui, tab, next);
    }
}

/// 跳页优先于旧视口滚动和预取。
#[allow(clippy::too_many_arguments)]
fn sync_scroll_and_zoom_settle(
    ui: &mut Ui<'_>, tab: &mut ReaderTabView, rect: Rect, scroll_resp: &cpui::Response,
    rows: &[ReaderPageRow], visible_pages: &[usize], missing_pages: &[usize], actions: &mut Vec<UiAction>,
) {
    if let Some(target) = tab.pending_scroll_to_page {
        if !tab.fit_width_applied || rect.h <= 10.0 { return; }
        let y = rows.iter().find(|r| r.items.iter().any(|(p, _, _)| *p == target)).map_or(0.0, |r| (r.top_y - 12.0).max(0.0));
        ui.set_scroll_offset(scroll_resp, y);
        (tab.scroll_y, tab.pending_scroll_to_page) = (y, None);
    } else if ui.scroll_metrics(scroll_resp).is_some() && !actions.iter().any(|a| matches!(a, UiAction::Reader(ReaderAction::JumpToPage { .. }))) {
        tab.scroll_y = ui.scroll_offset(scroll_resp);
        let probe = tab.scroll_y + rect.h * 0.35;
        if let Some(cur) = rows.iter().find(|r| probe >= r.top_y && probe <= r.top_y + r.height + 12.0).and_then(|r| r.items.first().map(|(p, _, _)| *p)) && cur != tab.page_index {
            (tab.page_index, tab.page_jump_input) = (cur, (cur + 1).to_string());
            actions.push(UiAction::Reader(ReaderAction::SyncCurrentPage { tab_id: tab.id.clone(), page_index: cur }));
        }
    }
    if !missing_pages.is_empty() && tab.zoom_dirty_at.is_none() {
        actions.push(UiAction::Reader(ReaderAction::EnsurePagesRendered { tab_id: tab.id.clone(), pages: missing_pages.to_vec() }));
    }
    if let Some(dirty_at) = tab.zoom_dirty_at {
        let elapsed = ui.elapsed().as_secs_f64() - dirty_at;
        if elapsed >= ZOOM_SETTLE_SECS {
            tab.zoom_dirty_at = None;
            let pages = if visible_pages.is_empty() { vec![tab.page_index] } else { visible_pages.to_vec() };
            actions.push(UiAction::Reader(ReaderAction::SettleZoom { tab_id: tab.id.clone(), pages }));
        } else { ui.request_repaint_after(Duration::from_millis(((ZOOM_SETTLE_SECS + 0.01 - elapsed) * 1000.0).max(16.0) as u64)); }
    }
}

/// 渲染「纯文本选词」完整纸面视图（每段均可点击装入右侧摘录与翻译区）。
fn render_text_selection_sheet(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, border: Color) {
    let lines: Vec<String> = tab.page_text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    ui.column().w_fill().p(18).gap(10).rounded(11).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.heading(&tab.title);
        ui.text(format_args!("{} 纯文本选词 · 第 {} / {} 页（点击任意段落即可批注或翻译）", tab.kind, tab.page_index + 1, tab.page_count.max(1))).text_sm().muted();
        ui.separator();
        if lines.is_empty() { ui.text("本页暂无文本层，可点击上方「OCR」识别正文。").muted(); }
        else {
            for line in &lines {
                let (_, resp) = ui.row().w_fill().px(8).py(5).rounded(6).hover(|s| s.bg(palette.accent_soft)).children_with_response(|ui| { ui.text(line); });
                if resp.clicked() { tab.excerpt_text = line.clone(); }
            }
        }
    });
}
