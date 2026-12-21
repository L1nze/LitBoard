//! 顶层交互式 PDF / EPUB 阅读标签页：支持 PDFium 真光栅渲染、扫描件 OCR 横幅与阅读工具栏。

#[path = "reader_canvas.rs"]
mod reader_canvas;

use crate::reader_panel::render_reader_workbench;
use crate::reader_types::{ReaderAction, ReaderTabView, ReaderToolMode};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{Color, IconName, Shortcut, Ui};

/// 渲染当前激活的交互式阅读标签页（工具栏 + 扫描件横幅 + 大纲 + 画布 + 工作台）。
pub(crate) fn render_reader_view(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let Some(active_id) = state.active_tab_id.clone() else { return };
    let Some(pos) = state.reader_tabs.iter().position(|t| t.id == active_id) else { return };
    let mut tab = state.reader_tabs[pos].clone();
    if !tab.settings_synced {
        tab.settings_synced = true;
        actions.push(UiAction::Reader(ReaderAction::SyncSettings { tab_id: tab.id.clone() }));
    }
    handle_reader_zoom_shortcuts(ui, &tab, actions);
    let prev_search = tab.search_query.clone();
    ui.column().fill().px(8).gap(8).children(|ui| {
        render_reader_toolbar(ui, &mut tab, palette, actions);
        render_pdfium_notice_if_missing(ui, &tab, palette);
        render_scanned_ocr_banner(ui, &tab, palette, actions);
        ui.row().fill().gap(8).children(|ui| {
            render_outline_pane(ui, &mut tab, palette);
            render_page_canvas_or_text(ui, &mut tab, palette, actions);
            render_reader_workbench(ui, &mut tab, palette, actions);
        });
    });
    let (changed, tab_id, query) = (tab.search_query != prev_search, tab.id.clone(), tab.search_query.clone());
    state.reader_tabs[pos] = tab;
    if changed { actions.push(UiAction::Reader(ReaderAction::SearchInPage { tab_id, query })); }
}

/// 缺少 `pdfium.dll` 降级运行时在工具栏下方显式提示，绝不静默伪造黑块。
fn render_pdfium_notice_if_missing(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette) {
    let Some(notice) = &tab.pdfium_notice else { return };
    ui.row().w_fill().px(10).py(5).gap(6).items_center().rounded(8).bg(palette.amber_soft).children(|ui| {
        ui.icon(IconName::Warning).size(14).text_color(palette.amber_text);
        ui.text(notice).text_sm().text_color(palette.amber_text);
    });
}

/// 检测到疑似无文本层扫描件 PDF 时展示磨砂顶部自动 OCR 识别横幅。
fn render_scanned_ocr_banner(
    ui: &mut Ui<'_>,
    tab: &ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if !tab.is_scanned_no_text || tab.ocr_banner_dismissed || tab.ocr_running {
        return;
    }
    let border = ui.theme().border;
    ui.row().w_fill().px(10).py(6).gap(8).items_center().rounded(9).bg(palette.amber_soft).border(1, border).children(|ui| {
        ui.icon(IconName::Sparkle).size(14).text_color(palette.amber_text);
        ui.text("本文档缺少文本层（疑似扫描件），划词与全文检索需先识别").text_sm().text_color(palette.amber_text);
        ui.spacer();
        if ui.button("OCR 本页").outline().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: false }));
        }
        if ui.button("OCR 全文").primary().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: true }));
        }
        if ui.button("× 关闭").ghost().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::DismissOcrBanner { tab_id: tab.id.clone() }));
        }
    });
}

/// 渲染阅读器顶部工具栏（缩放/适合宽度、翻页、工具切换、旋转/底色/双页/外部打开与检索）。
fn render_reader_toolbar(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.row().w_fill().px(10).py(6).gap(6).items_center().rounded(9).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.row().px(6).py(2).rounded(999).bg(palette.green_soft).children(|ui| {
            ui.text(&tab.kind).text_sm().text_color(palette.green_text).font_semibold();
        });
        render_zoom_and_page_controls(ui, tab, actions);
        ui.vertical_separator();
        render_tool_and_view_controls(ui, tab, palette, actions);
        ui.vertical_separator();
        render_layout_and_external_controls(ui, tab, actions);
        ui.spacer();
        ui.text_input(&mut tab.search_query).icon(IconName::Search).placeholder("文内检索…").w(108).small();
        if ui.button("返回库").ghost().small().tooltip("返回文献库主视图").clicked() {
            actions.push(UiAction::SelectTab(None));
        }
    });
}

/// 渲染缩放（− / % / + / 适合宽度）与翻页/页码跳转控件。
fn render_zoom_and_page_controls(ui: &mut Ui<'_>, tab: &mut ReaderTabView, actions: &mut Vec<UiAction>) {
    if ui.button("缩小").icon(IconName::ZoomOut).icon_only().ghost().small().disabled(tab.zoom_pct <= 50).tooltip("缩小画面").clicked() {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: tab.zoom_pct.saturating_sub(25).max(50) }));
    }
    if ui.button(format!("{}%", tab.zoom_pct)).ghost().small().tooltip("重置为 100%").clicked() {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: 100 }));
    }
    if ui.button("放大").icon(IconName::ZoomIn).icon_only().ghost().small().disabled(tab.zoom_pct >= 300).tooltip("放大画面 (Ctrl+=)").clicked() {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: (tab.zoom_pct + 25).min(300) }));
    }
    if ui.button("适合宽度").ghost().small().tooltip("适合中间阅读宽度（125%）").clicked() {
        actions.push(UiAction::Reader(ReaderAction::FitWidth { tab_id: tab.id.clone() }));
    }
    ui.vertical_separator();
    if ui.button("上页").icon(IconName::ChevronLeft).icon_only().outline().small().disabled(tab.page_index == 0).tooltip("上一页").clicked() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: tab.page_index }));
    }
    let jump_resp = ui.text_input(&mut tab.page_jump_input).w(36).small().response();
    ui.text(format_args!("/ {}", tab.page_count.max(1))).text_sm().muted().tabular_nums(true);
    let jump_click = ui.button("跳").ghost().small().clicked();
    if (jump_resp.submitted() || jump_click) && let Ok(page) = tab.page_jump_input.trim().parse::<usize>() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: page }));
    }
    if ui.button("下页").icon(IconName::ChevronRight).icon_only().outline().small().disabled(tab.page_index + 1 >= tab.page_count.max(1)).tooltip("下一页").clicked() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: tab.page_index + 2 }));
    }
}

/// 渲染「划词选字 / 框选识公式」、图文/纯文本切换与 OCR 按钮。
fn render_tool_and_view_controls(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let mut tool = usize::from(tab.tool_mode == ReaderToolMode::FormulaCrop);
    if ui.segmented(&mut tool).small().children(|g| { g.item(0, "划词选字"); g.item(1, "框选识公式"); }) {
        tab.tool_mode = if tool == 1 { ReaderToolMode::FormulaCrop } else { ReaderToolMode::TextSelect };
        tab.drag_anchor_norm = None;
        tab.drag_current_norm = None;
    }
    let mut mode = usize::from(!tab.bitmap_mode);
    if ui.segmented(&mut mode).small().children(|g| { g.item(0, "图文"); g.item(1, "纯文本"); }) {
        actions.push(UiAction::Reader(ReaderAction::ToggleViewMode { tab_id: tab.id.clone(), bitmap_mode: mode == 0 }));
    }
    if tab.ocr_running {
        ui.row().px(6).py(2).rounded(999).bg(palette.amber_soft).children(|ui| {
            ui.text(format_args!("OCR {}%", tab.ocr_progress_pct)).text_sm().text_color(palette.amber_text);
        });
        if ui.button("取消").danger().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::CancelOcr { tab_id: tab.id.clone() }));
        }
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
    let spread_clicked = if tab.spread_two_page {
        ui.button(spread_label).icon(IconName::Layers).primary().small().tooltip("切换单页 / 双页并排").clicked()
    } else {
        ui.button(spread_label).icon(IconName::Layers).ghost().small().tooltip("切换单页 / 双页并排").clicked()
    };
    if spread_clicked {
        actions.push(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: tab.id.clone() }));
    }
    if ui.button("外部打开").icon(IconName::ExternalLink).ghost().small().tooltip("用系统默认程序打开当前文件").clicked() {
        actions.push(UiAction::Reader(ReaderAction::OpenExternalReader { tab_id: tab.id.clone() }));
    }
}

/// 渲染左侧 176px 文档大纲与文内命中列表。
fn render_outline_pane(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette) {
    let border = ui.theme().border;
    ui.column().w(176).h_fill().p(10).gap(8).rounded(10).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.text("文档大纲").text_sm().font_semibold().muted();
        if !tab.ocr_status.is_empty() {
            ui.row().w_fill().px(6).py(3).rounded(6).bg(palette.accent_soft).children(|ui| {
                ui.text(&tab.ocr_status).text_sm().text_color(palette.accent_text);
            });
        }
        ui.scroll().fill().gap(4).children(|ui| {
            if tab.outline.is_empty() {
                ui.text("未检测到章节目录").text_sm().muted();
            } else {
                for item in &tab.outline { ui.text(item).text_sm().truncate(); }
            }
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

/// 响应阅读器缩放快捷键（`Ctrl+=` 放大、`Ctrl+-` 缩小、`Ctrl+0` 还原 100%）。
fn handle_reader_zoom_shortcuts(ui: &Ui<'_>, tab: &ReaderTabView, actions: &mut Vec<UiAction>) {
    if ui.shortcut_pressed(Shortcut::command('=')) || ui.shortcut_pressed(Shortcut::command('+')) {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: (tab.zoom_pct + 25).min(300) }));
    } else if ui.shortcut_pressed(Shortcut::command('-')) {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: tab.zoom_pct.saturating_sub(25).max(50) }));
    } else if ui.shortcut_pressed(Shortcut::command('0')) {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: 100 }));
    }
}

/// 渲染中央阅读纸面：支持 `50%–300%` 真缩放、纵横双向自由滚动与顺滑流式划词。
fn render_page_canvas_or_text(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let (border, paper_bg) = (ui.theme().border, Color::hex(tab.paper_theme.paper_bg_hex()));
    ui.scroll().both_axes().fill().p(12).gap(10).children(|ui| {
        if tab.bitmap_mode && let Some(bitmap) = tab.page_bitmap.clone() {
            let ((bw, bh), scale) = (bitmap.size(), f32::from(tab.zoom_pct) / 100.0);
            let base_w = if tab.spread_two_page && tab.second_page_bitmap.is_some() { 500.0 } else { 680.0 };
            let disp_w = (base_w * scale).clamp(240.0, 2200.0);
            let disp_h = disp_w * (bh.max(1) as f32) / (bw.max(1) as f32);
            let (second_bmp, page_next, total) = (tab.spread_two_page.then(|| tab.second_page_bitmap.clone()).flatten(), tab.page_index + 2, tab.page_count.max(1));
            let row_w = if second_bmp.is_some() { disp_w * 2.0 + 38.0 } else { disp_w + 14.0 };
            ui.row().w(row_w).items_start().gap(10).children(|ui| {
                ui.column().p(6).gap(4).rounded(8).bg(paper_bg).border(1, border).children(|ui| {
                    reader_canvas::render_interactive_pdf_page(ui, tab, &bitmap, disp_w, disp_h, actions);
                    ui.text(format_args!("第 {} / {total} 页 · {}×{} · {}% · {}°", tab.page_index + 1, bw, bh, tab.zoom_pct, tab.rotation_deg)).text_sm().muted();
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
}

/// 渲染「纯文本选词」完整纸面视图（每段均可点击装入右侧摘录与翻译区）。
fn render_text_selection_sheet(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette, border: Color) {
    let lines: Vec<String> = tab.page_text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    ui.column().w_fill().p(18).gap(10).rounded(11).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.heading(&tab.title);
        ui.text(format_args!("{} 纯文本选词 · 第 {} / {} 页（点击任意段落即可批注或翻译）", tab.kind, tab.page_index + 1, tab.page_count.max(1)))
            .text_sm().muted();
        ui.separator();
        if lines.is_empty() {
            ui.text("本页暂无文本层，可点击上方「OCR」识别正文。").muted();
        } else {
            for line in &lines {
                let (_, resp) = ui.row().w_fill().px(8).py(5).rounded(6).hover(|s| s.bg(palette.accent_soft))
                    .children_with_response(|ui| { ui.text(line); });
                if resp.clicked() { tab.excerpt_text = line.clone(); }
            }
        }
    });
}
