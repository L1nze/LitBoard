//! 顶层交互式 PDF / EPUB 阅读标签页：支持真实 RGBA 位图缩放渲染、页码跳转、选词与 OCR。

use crate::reader_panel::render_reader_workbench;
use crate::reader_types::{ReaderAction, ReaderTabView};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染当前激活的交互式阅读标签页（工具栏 + 左侧大纲/命中 + 中央位图/文本纸面 + 右侧工作台）。
pub(crate) fn render_reader_view(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let Some(active_id) = state.active_tab_id.clone() else { return };
    let Some(pos) = state.reader_tabs.iter().position(|t| t.id == active_id) else { return };
    let mut tab = state.reader_tabs[pos].clone();
    let prev_search = tab.search_query.clone();
    ui.column().fill().p(10).gap(8).bg(palette.page_bg).children(|ui| {
        render_reader_toolbar(ui, &mut tab, palette, actions);
        ui.row().fill().gap(8).children(|ui| {
            render_outline_pane(ui, &mut tab, palette);
            render_page_canvas_or_text(ui, &mut tab, palette);
            render_reader_workbench(ui, &mut tab, palette, actions);
        });
    });
    let search_changed = tab.search_query != prev_search;
    let search_query = tab.search_query.clone();
    let tab_id = tab.id.clone();
    state.reader_tabs[pos] = tab;
    if search_changed {
        actions.push(UiAction::ReaderSearch(tab_id, search_query));
    }
}

/// 渲染阅读器顶部工具栏（缩放、翻页/页码跳转、图文/纯文本切换、OCR 与文内检索）。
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
        render_mode_and_ocr_controls(ui, tab, palette, actions);
        ui.spacer();
        ui.text_input(&mut tab.search_query).icon(IconName::Search).placeholder("文内检索…").w(128).small();
        if ui.button("返回库").ghost().small().tooltip("返回文献库主视图").clicked() {
            actions.push(UiAction::SelectTab(None));
        }
    });
}

/// 渲染缩放（− / 100% / +）与翻页/页码跳转控件。
fn render_zoom_and_page_controls(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    actions: &mut Vec<UiAction>,
) {
    if ui.button("缩小").icon(IconName::ZoomOut).icon_only().ghost().small().disabled(tab.zoom_pct <= 50).tooltip("缩小画面").clicked() {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: tab.zoom_pct.saturating_sub(25).max(50) }));
    }
    if ui.button(format!("{}%", tab.zoom_pct)).ghost().small().tooltip("重置为 100%").clicked() {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: 100 }));
    }
    if ui.button("放大").icon(IconName::ZoomIn).icon_only().ghost().small().disabled(tab.zoom_pct >= 250).tooltip("放大画面").clicked() {
        actions.push(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab.id.clone(), zoom_pct: (tab.zoom_pct + 25).min(250) }));
    }
    ui.vertical_separator();
    if ui.button("上页").icon(IconName::ChevronLeft).icon_only().outline().small().disabled(tab.page_index == 0).tooltip("上一页").clicked() {
        actions.push(UiAction::ReaderPrevPage(tab.id.clone()));
    }
    let jump_resp = ui.text_input(&mut tab.page_jump_input).w(40).small().response();
    ui.text(format_args!("/ {}", tab.page_count.max(1))).text_sm().muted().tabular_nums(true);
    let jump_click = ui.button("跳转").ghost().small().clicked();
    if (jump_resp.submitted() || jump_click) && let Ok(page) = tab.page_jump_input.trim().parse::<usize>() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: page }));
    }
    if ui.button("下页").icon(IconName::ChevronRight).icon_only().outline().small().disabled(tab.page_index + 1 >= tab.page_count.max(1)).tooltip("下一页").clicked() {
        actions.push(UiAction::ReaderNextPage(tab.id.clone()));
    }
}

/// 渲染「图文画面 / 纯文本选词」模式开关与 OCR 触发/进度/取消控件。
fn render_mode_and_ocr_controls(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let mut mode = usize::from(!tab.bitmap_mode);
    if ui.segmented(&mut mode).small().children(|g| {
        g.item(0, "图文画面");
        g.item(1, "纯文本选词");
    }) {
        actions.push(UiAction::Reader(ReaderAction::ToggleViewMode { tab_id: tab.id.clone(), bitmap_mode: mode == 0 }));
    }
    if tab.ocr_running {
        ui.row().px(6).py(2).rounded(999).bg(palette.amber_soft).children(|ui| {
            ui.text(format_args!("OCR {}%", tab.ocr_progress_pct)).text_sm().text_color(palette.amber_text);
        });
        if ui.button("取消 OCR").danger().small().clicked() {
            actions.push(UiAction::Reader(ReaderAction::CancelOcr { tab_id: tab.id.clone() }));
        }
    } else {
        if ui.button("OCR 本页").icon(IconName::Sparkle).outline().small().tooltip("使用 litboard-ocr 识别当前页并写入全文检索").clicked() {
            actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: false }));
        }
        if ui.button("OCR 全文").ghost().small().tooltip("批量 OCR 全文并写入 FulltextStore").clicked() {
            actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: true }));
        }
    }
}

/// 渲染左侧 188px 文档大纲、文内命中与一键选句列表。
fn render_outline_pane(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette) {
    let border = ui.theme().border;
    ui.column().w(188).h_fill().p(10).gap(8).rounded(10).bg(palette.card_bg).border(1, border).children(|ui| {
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
                for item in &tab.outline {
                    ui.text(item).text_sm().truncate();
                }
            }
            if !tab.search_hits.is_empty() {
                ui.separator();
                ui.text(format_args!("命中 ({})", tab.search_hits.len())).text_sm().font_semibold().text_color(palette.accent_text);
                for hit in tab.search_hits.iter().take(6) {
                    if ui.button(hit).ghost().small().clicked() {
                        tab.excerpt_text = hit.clone();
                    }
                }
            }
        });
    });
}

/// 渲染中央阅读纸面：支持真实 `cpui::Bitmap` 图文渲染与可点击纯文本选词。
fn render_page_canvas_or_text(ui: &mut Ui<'_>, tab: &mut ReaderTabView, palette: &UiPalette) {
    let border = ui.theme().border;
    ui.scroll().fill().p(12).gap(10).children(|ui| {
        if tab.bitmap_mode && let Some(bitmap) = tab.page_bitmap.clone() {
            let (bw, bh) = bitmap.size();
            let scale = f32::from(tab.zoom_pct) / 100.0;
            let disp_w = (360.0 * scale).clamp(220.0, 1100.0);
            let disp_h = disp_w * (bh.max(1) as f32) / (bw.max(1) as f32);
            ui.column().w_fill().items_center().gap(8).children(|ui| {
                ui.column().p(6).gap(4).rounded(8).bg(cpui::Color::hex(0xffffff)).border(1, border).shadow_sm().children(|ui| {
                    ui.image(&bitmap).size(disp_w, disp_h);
                    ui.text(format_args!("第 {} / {} 页 · RGBA 位图 {}×{} · {}%", tab.page_index + 1, tab.page_count.max(1), bw, bh, tab.zoom_pct)).text_sm().muted();
                });
                render_quick_select_lines(ui, tab, palette, border);
            });
        } else {
            render_text_selection_sheet(ui, tab, palette, border);
        }
    });
}

/// 在图文纸面下方提供点击即选中段落条，方便快速发起高亮批注与翻译。
fn render_quick_select_lines(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    border: cpui::Color,
) {
    let lines: Vec<String> = tab.page_text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    if lines.is_empty() {
        return;
    }
    ui.column().w_fill().p(10).gap(4).rounded(9).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.text("点击下方文本层句段载入右侧批注 / 翻译选区：").text_sm().muted();
        for line in lines.iter().take(8) {
            let (_, resp) = ui
                .row().w_fill().px(8).py(4).rounded(6).bg(palette.surface_2)
                .hover(|s| s.bg(palette.accent_soft))
                .children_with_response(|ui| { ui.text(line).text_sm(); });
            if resp.clicked() {
                tab.excerpt_text = line.clone();
            }
        }
    });
}

/// 渲染「纯文本选词」完整纸面视图（每段均可点击装入右侧摘录与翻译区）。
fn render_text_selection_sheet(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    border: cpui::Color,
) {
    let lines: Vec<String> = tab.page_text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    ui.column().w_fill().p(18).gap(10).rounded(11).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.heading(&tab.title);
        ui.text(format_args!("{} 纯文本选词 · 第 {} / {} 页（点击任意段落即可批注或翻译）", tab.kind, tab.page_index + 1, tab.page_count.max(1)))
            .text_sm().muted();
        ui.separator();
        if lines.is_empty() {
            ui.text("本页暂无文本层，可点击上方「OCR 本页」识别正文。").muted();
        } else {
            for line in &lines {
                let (_, resp) = ui
                    .row().w_fill().px(8).py(5).rounded(6).hover(|s| s.bg(palette.accent_soft))
                    .children_with_response(|ui| { ui.text(line); });
                if resp.clicked() {
                    tab.excerpt_text = line.clone();
                }
            }
        }
    });
}
