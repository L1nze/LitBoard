//! 顶层交互式 PDF / EPUB 阅读标签页：支持 HiDPI 清晰渲染、动态适合宽度、Ctrl+滚轮缩放与左右可调分栏。

#[path = "reader_canvas.rs"]
mod reader_canvas;

use crate::reader_panel::render_reader_workbench;
use crate::reader_types::{ReaderAction, ReaderTabView, ReaderToolMode};
use crate::right_panel::render_detail_panel;
use crate::right_panels_extra::render_ai_panel;
use crate::state::{UiAction, UiViewState};
use crate::state_types::RightPanelTab;
use crate::theme::UiPalette;
use cpui::{Color, IconName, Key, Shortcut, Ui};

/// 渲染当前激活的交互式阅读标签页（与文献库共用左右可调分栏、抽屉开关与最右图标轨）。
pub(crate) fn render_reader_view(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let Some(active_id) = state.active_tab_id.clone() else { return };
    let Some(pos) = state.reader_tabs.iter().position(|t| t.id == active_id) else { return };
    let mut tab = state.reader_tabs[pos].clone();
    if !tab.settings_synced {
        tab.settings_synced = true;
        actions.push(UiAction::Reader(ReaderAction::SyncSettings { tab_id: tab.id.clone() }));
    }
    let prev_search = tab.search_query.clone();
    let mut toolbar_focused = false;
    let focus_search = ui.shortcut_pressed(Shortcut::command('f'));
    ui.column().fill().px(6).gap(6).overflow_hidden().children(|ui| {
        render_reader_toolbar(ui, &mut tab, palette, actions, focus_search, &mut toolbar_focused);
        render_pdfium_notice_if_missing(ui, &tab, palette);
        render_scanned_ocr_banner(ui, &tab, palette, actions);
        ui.row().fill().overflow_hidden().children(|ui| {
            if state.left_sidebar_collapsed {
                render_reader_center_and_right(ui, state, &mut tab, palette, actions);
            } else {
                let mut left_w = state.left_sidebar_width;
                ui.resizable(&mut left_w).min(168).max(320)
                    .first(|ui| render_outline_pane(ui, &mut tab, palette))
                    .second(|ui| render_reader_center_and_right(ui, state, &mut tab, palette, actions));
                state.left_sidebar_width = left_w;
            }
        });
    });
    if !toolbar_focused {
        handle_reader_shortcuts(ui, &mut tab, actions);
    }
    let (changed, tab_id, query) = (tab.search_query != prev_search, tab.id.clone(), tab.search_query.clone());
    state.reader_tabs[pos] = tab;
    if changed { actions.push(UiAction::Reader(ReaderAction::SearchInPage { tab_id, query })); }
}

/// 渲染阅读器中间画布与右侧可拖拽多面板（阅读工作台 / AI 助手 / 文献详情）。
fn render_reader_center_and_right(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    if state.right_sidebar_collapsed {
        render_page_canvas_or_text(ui, tab, palette, actions);
        return;
    }
    let mut right_w = state.right_sidebar_width;
    ui.resizable(&mut right_w).size_second().min(256).max(460)
        .first(|ui| render_page_canvas_or_text(ui, tab, palette, actions))
        .second(|ui| render_reader_right_pane(ui, state, tab, palette, actions));
    state.right_sidebar_width = right_w;
}

/// 渲染阅读模式下的右侧面板容器（响应最右 42px 图标轨切换阅读工作台 / AI 助手 / 文献详情）。
fn render_reader_right_pane(
    ui: &mut Ui<'_>, state: &mut UiViewState, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.column().fill().rounded(12).bg(palette.glass_panel).border(1, palette.glass_rim).overflow_hidden().children(|ui| {
        match state.right_panel {
            RightPanelTab::AnnotationsNotes => render_reader_workbench(ui, tab, palette, actions),
            RightPanelTab::AiAssistant => render_ai_panel(ui, state, palette, actions),
            RightPanelTab::Detail => render_detail_panel(ui, state, palette, actions),
        }
    });
}

/// 缺少 `pdfium.dll` 降级运行时在工具栏下方显式提示，绝不静默伪造黑块。
fn render_pdfium_notice_if_missing(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette) {
    let Some(notice) = &tab.pdfium_notice else { return };
    ui.row().w_fill().px(10).py(5).gap(6).items_center().rounded(8).bg(palette.amber_soft).children(|ui| {
        ui.icon(IconName::Warning).size(14).text_color(palette.amber_text);
        ui.text(notice).text_sm().text_color(palette.amber_text);
    });
}

/// 检测到疑似无文本层扫描件 PDF 时展示顶部自动 OCR 识别横幅。
fn render_scanned_ocr_banner(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if !tab.is_scanned_no_text || tab.ocr_banner_dismissed || tab.ocr_running { return; }
    let border = ui.theme().border;
    ui.row().w_fill().px(10).py(6).gap(8).items_center().rounded(9).bg(palette.amber_soft).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(14).text_color(palette.amber_text);
        ui.text("本文档缺少文本层（疑似扫描件），划词与全文检索需先识别").text_sm().text_color(palette.amber_text);
        ui.spacer();
        if ui.button("OCR 本页").outline().small().clicked() { actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: false })); }
        if ui.button("OCR 全文").primary().small().clicked() { actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: true })); }
        if ui.button("× 关闭").ghost().small().clicked() { actions.push(UiAction::Reader(ReaderAction::DismissOcrBanner { tab_id: tab.id.clone() })); }
    });
}

/// 渲染阅读器顶部工具栏（缩放/适合宽度、翻页、工具切换、旋转/底色/双页/外部打开与文内检索）。
fn render_reader_toolbar(
    ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>,
    focus_search: bool, toolbar_focused: &mut bool,
) {
    ui.row().w_fill().px(10).py(6).gap(6).items_center().rounded(10).bg(palette.glass_panel).border(1, palette.glass_rim).children(|ui| {
        ui.row().px(6).py(2).rounded(999).bg(palette.green_soft).children(|ui| {
            ui.text(&tab.kind).text_sm().text_color(palette.green_text).font_semibold();
        });
        render_zoom_and_page_controls(ui, tab, actions, toolbar_focused);
        ui.vertical_separator();
        render_tool_and_view_controls(ui, tab, palette, actions);
        ui.vertical_separator();
        render_layout_and_external_controls(ui, tab, actions);
        ui.spacer();
        let search_resp = ui.text_input(&mut tab.search_query).icon(IconName::Search).placeholder("文内检索 (Ctrl+F)…").w(124).small().response();
        if focus_search { ui.focus(&search_resp); }
        if search_resp.focused() { *toolbar_focused = true; }
        if ui.button("返回库").ghost().small().tooltip("返回文献库主视图").clicked() {
            actions.push(UiAction::SelectTab(None));
        }
    });
}

/// 渲染缩放（− / % / + / 适合宽度）与翻页/页码跳转控件。
fn render_zoom_and_page_controls(ui: &mut Ui<'_>, tab: &mut ReaderTabView, actions: &mut Vec<UiAction>, toolbar_focused: &mut bool) {
    if ui.button("缩小").icon(IconName::ZoomOut).icon_only().ghost().small().disabled(tab.zoom_pct <= 50).tooltip("缩小画面 (- / Ctrl+滚轮)").clicked() {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: tab.zoom_pct.saturating_sub(20).max(50) }));
    }
    if ui.button(format!("{}%", tab.zoom_pct)).ghost().small().tooltip("适合当前窗口宽度 (0 / Ctrl+0)").clicked() {
        actions.push(UiAction::Reader(ReaderAction::FitWidth { tab_id: tab.id.clone() }));
    }
    if ui.button("放大").icon(IconName::ZoomIn).icon_only().ghost().small().disabled(tab.zoom_pct >= 300).tooltip("放大画面 (+ / Ctrl+滚轮)").clicked() {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: (tab.zoom_pct + 20).min(300) }));
    }
    if ui.button("适合宽度").ghost().small().tooltip("贴合当前中间阅读区宽度 (0)").clicked() {
        actions.push(UiAction::Reader(ReaderAction::FitWidth { tab_id: tab.id.clone() }));
    }
    ui.vertical_separator();
    if ui.button("上页").icon(IconName::ChevronLeft).icon_only().outline().small().disabled(tab.page_index == 0).tooltip("上一页 (← / PageUp)").clicked() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: tab.page_index }));
    }
    let jump_resp = ui.text_input(&mut tab.page_jump_input).w(36).small().response();
    if jump_resp.focused() { *toolbar_focused = true; }
    ui.text(format_args!("/ {}", tab.page_count.max(1))).text_sm().muted().tabular_nums(true);
    let jump_click = ui.button("跳").ghost().small().clicked();
    if (jump_resp.submitted() || jump_click) && let Ok(page) = tab.page_jump_input.trim().parse::<usize>() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: page }));
    }
    if ui.button("下页").icon(IconName::ChevronRight).icon_only().outline().small().disabled(tab.page_index + 1 >= tab.page_count.max(1)).tooltip("下一页 (→ / PageDown)").clicked() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: tab.page_index + 2 }));
    }
}

/// 渲染「划词选字 / 框选识公式」、图文/纯文本切换与 OCR 按钮。
fn render_tool_and_view_controls(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let mut tool = usize::from(tab.tool_mode == ReaderToolMode::FormulaCrop);
    if ui.segmented(&mut tool).small().children(|g| { g.item(0, "划词选字"); g.item(1, "框选识公式"); }) {
        tab.tool_mode = if tool == 1 { ReaderToolMode::FormulaCrop } else { ReaderToolMode::TextSelect };
        (tab.drag_anchor_norm, tab.drag_current_norm) = (None, None);
    }
    let mut mode = usize::from(!tab.bitmap_mode);
    if ui.segmented(&mut mode).small().children(|g| { g.item(0, "图文"); g.item(1, "纯文本"); }) {
        actions.push(UiAction::Reader(ReaderAction::ToggleViewMode { tab_id: tab.id.clone(), bitmap_mode: mode == 0 }));
    }
    if tab.ocr_running {
        ui.row().px(6).py(2).rounded(999).bg(palette.amber_soft).children(|ui| {
            ui.text(format_args!("OCR {}%", tab.ocr_progress_pct)).text_sm().text_color(palette.amber_text);
        });
        if ui.button("取消").danger().small().clicked() { actions.push(UiAction::Reader(ReaderAction::CancelOcr { tab_id: tab.id.clone() })); }
    } else if ui.button("OCR").icon(IconName::Sparkle).outline().small().tooltip("识别当前页并写入全文检索").clicked() {
        actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: false }));
    }
}

/// 渲染顺时针旋转、阅读底色切换、双页并排与外部程序打开按钮。
fn render_layout_and_external_controls(ui: &mut Ui<'_>, tab: &ReaderTabView, actions: &mut Vec<UiAction>) {
    if ui.button("旋转").icon(IconName::Refresh).ghost().small().tooltip("顺时针旋转 90°").clicked() {
        actions.push(UiAction::Reader(ReaderAction::RotateClockwise { tab_id: tab.id.clone() }));
    }
    if ui.button(tab.paper_theme.label()).ghost().small().tooltip("切换阅读底色（保留原色 / 羊皮纸 / 夜间）").clicked() {
        actions.push(UiAction::Reader(ReaderAction::CyclePaperTheme { tab_id: tab.id.clone() }));
    }
    let spread_label = if tab.spread_two_page { "双页" } else { "单页" };
    let spread_btn = if tab.spread_two_page { ui.button(spread_label).icon(IconName::Layers).primary().small() } else { ui.button(spread_label).icon(IconName::Layers).ghost().small() };
    if spread_btn.tooltip("切换单页 / 双页并排").clicked() {
        actions.push(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: tab.id.clone() }));
    }
    if ui.button("外部打开").icon(IconName::ExternalLink).ghost().small().tooltip("用系统默认程序打开当前文件").clicked() {
        actions.push(UiAction::Reader(ReaderAction::OpenExternalReader { tab_id: tab.id.clone() }));
    }
}

/// 渲染左侧可拖拽缩放的文档大纲与文内命中列表（复用文献库左侧栏样式）。
fn render_outline_pane(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette) {
    ui.column().fill().p(10).gap(8).rounded(12).bg(palette.glass_sidebar).border(1, palette.glass_rim).children(|ui| {
        ui.text("文档大纲").text_sm().font_semibold().muted();
        if !tab.ocr_status.is_empty() {
            ui.row().w_fill().px(6).py(3).rounded(6).bg(palette.accent_soft).children(|ui| {
                ui.text(&tab.ocr_status).text_sm().text_color(palette.accent_text);
            });
        }
        ui.scroll().fill().gap(4).children(|ui| {
            if tab.outline.is_empty() { ui.text("未检测到章节目录").text_sm().muted(); }
            else { for item in &tab.outline { ui.text(item).text_sm().truncate(); } }
            if !tab.search_hits.is_empty() {
                ui.separator();
                ui.text(format_args!("命中 ({})", tab.search_hits.len())).text_sm().font_semibold().text_color(palette.accent_text);
                for hit in tab.search_hits.iter().take(6) {
                    if ui.button(hit).ghost().small().clicked() { tab.excerpt_text = hit.clone(); }
                }
            }
        });
    });
}

/// 对齐 Electron 发布版阅读器键盘快捷键（翻页、缩放、适合宽度、Esc 清空搜索）。
fn handle_reader_shortcuts(ui: &Ui<'_>, tab: &mut ReaderTabView, actions: &mut Vec<UiAction>) {
    let (id, cur, total) = (tab.id.clone(), tab.page_index, tab.page_count.max(1));
    if ui.shortcut_pressed(Shortcut::command('=')) || ui.shortcut_pressed(Shortcut::command('+'))
        || ui.shortcut_pressed(Shortcut::new('=')) || ui.shortcut_pressed(Shortcut::new('+'))
    {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: id, zoom_pct: (tab.zoom_pct + 20).min(300) }));
    } else if ui.shortcut_pressed(Shortcut::command('-')) || ui.shortcut_pressed(Shortcut::new('-')) {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: id, zoom_pct: tab.zoom_pct.saturating_sub(20).max(50) }));
    } else if ui.shortcut_pressed(Shortcut::command('0')) || ui.shortcut_pressed(Shortcut::new('0')) {
        actions.push(UiAction::Reader(ReaderAction::FitWidth { tab_id: id }));
    } else if (ui.key_pressed(Key::Right) || ui.key_pressed(Key::PageDown)) && cur + 1 < total {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: id, page_1based: cur + 2 }));
    } else if (ui.key_pressed(Key::Left) || ui.key_pressed(Key::PageUp)) && cur > 0 {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: id, page_1based: cur }));
    } else if ui.key_pressed(Key::Escape) && !tab.search_query.is_empty() {
        tab.search_query.clear();
    }
}

/// 渲染中央阅读纸面：1:1 HiDPI 显示宽度、动态适合宽度居中、无左边缘裁切、支持 Ctrl+滚轮与捏合缩放。
fn render_page_canvas_or_text(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (border, paper_bg) = (ui.theme().border, Color::hex(tab.paper_theme.paper_bg_hex()));
    let vp_prev = f32::from(tab.viewport_w_px);
    let (_, host_resp) = ui.column().fill().rounded(12).bg(palette.glass_sidebar).border(1, palette.glass_rim).overflow_hidden().children_with_response(|ui| {
        ui.scroll().both_axes().fill().children(|ui| {
            if tab.bitmap_mode && let Some(bitmap) = tab.page_bitmap.clone() {
                let ((bw, bh), scale) = (bitmap.size(), f32::from(tab.zoom_pct) / 100.0);
                let page_pt_w = (tab.page_bounds[2] - tab.page_bounds[0]).clamp(320.0, 1000.0) as f32;
                let disp_w = (page_pt_w * (96.0 / 72.0) * scale).clamp(240.0, 2800.0);
                let disp_h = disp_w * (bh.max(1) as f32) / (bw.max(1) as f32);
                let (second_bmp, page_next, total) = (tab.spread_two_page.then(|| tab.second_page_bitmap.clone()).flatten(), tab.page_index + 2, tab.page_count.max(1));
                let content_w = if second_bmp.is_some() { disp_w * 2.0 + 38.0 } else { disp_w + 14.0 };
                let left_pad = if vp_prev > content_w + 24.0 { (vp_prev - content_w) * 0.5 } else { 12.0 };
                ui.row().w(content_w + left_pad + 12.0).pl(left_pad).pr(12.0).py(12.0).items_start().gap(10).children(|ui| {
                    ui.column().p(6).gap(4).rounded(8).bg(paper_bg).border(1, border).children(|ui| {
                        reader_canvas::render_interactive_pdf_page(ui, tab, &bitmap, disp_w, disp_h, actions);
                        ui.text(format_args!("第 {} / {total} 页 · {}×{}px · {}% · {}°", tab.page_index + 1, bw, bh, tab.zoom_pct, tab.rotation_deg)).text_sm().muted();
                    });
                    if let Some(bmp2) = second_bmp {
                        let (w2, h2) = bmp2.size();
                        reader_canvas::render_secondary_pdf_page(ui, &bmp2, (disp_w, disp_w * (h2.max(1) as f32) / (w2.max(1) as f32)), paper_bg, border, (page_next, total));
                    }
                });
            } else {
                render_text_selection_sheet(ui, tab, palette, border);
            }
        });
    });
    handle_viewport_sync_and_wheel_zoom(ui, tab, &host_resp, actions);
}

/// 同步中心视口逻辑宽度与屏幕 DPR，并处理 `Ctrl+鼠标滚轮` / 触控板捏合缩放（不触发页面滚动）。
fn handle_viewport_sync_and_wheel_zoom(ui: &mut Ui<'_>, tab: &ReaderTabView, scroll_resp: &cpui::Response, actions: &mut Vec<UiAction>) {
    let vp_w = scroll_resp.rect().w.round().clamp(0.0, u16::MAX as f32) as u16;
    let scale_x100 = (ui.scale_factor() * 100.0).round().clamp(100.0, 250.0) as u16;
    let vp_changed = vp_w >= 200 && (i32::from(vp_w) - i32::from(tab.viewport_w_px)).abs() >= 12;
    if vp_w >= 200 && (!tab.fit_width_applied || tab.render_dpr_x100 != scale_x100 || vp_changed) {
        actions.push(UiAction::Reader(ReaderAction::SyncViewport { tab_id: tab.id.clone(), viewport_w_px: vp_w, scale_x100 }));
    }
    if let Some(pinch) = ui.pinch_on(scroll_resp) {
        let next = if pinch.factor > 1.005 {
            ((f32::from(tab.zoom_pct) * pinch.factor).round() as u16).max(tab.zoom_pct + 10).min(300)
        } else if pinch.factor < 0.995 {
            ((f32::from(tab.zoom_pct) * pinch.factor).round() as u16).min(tab.zoom_pct.saturating_sub(10)).max(50)
        } else { tab.zoom_pct };
        if next != tab.zoom_pct { actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: next })); }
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
