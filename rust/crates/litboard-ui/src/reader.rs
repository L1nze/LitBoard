//! 顶层交互式 PDF / EPUB 阅读标签页：支持 PDFium 真光栅渲染、鼠标划词、批注叠加与框选识公式。

#[path = "reader_canvas.rs"]
mod reader_canvas;

use crate::reader_panel::render_reader_workbench;
use crate::reader_types::{ReaderAction, ReaderTabView, ReaderToolMode};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染当前激活的交互式阅读标签页（工具栏 + 降级提示 + 左侧大纲 + 中央画布 + 右侧工作台）。
pub(crate) fn render_reader_view(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let Some(active_id) = state.active_tab_id.clone() else { return };
    let Some(pos) = state.reader_tabs.iter().position(|t| t.id == active_id) else { return };
    let mut tab = state.reader_tabs[pos].clone();
    if !tab.settings_synced {
        tab.settings_synced = true;
        actions.push(UiAction::Reader(ReaderAction::SyncSettings { tab_id: tab.id.clone() }));
    }
    let prev_search = tab.search_query.clone();
    ui.column().fill().px(8).gap(8).children(|ui| {
        render_reader_toolbar(ui, &mut tab, palette, actions);
        render_pdfium_notice_if_missing(ui, &tab, palette);
        ui.row().fill().gap(8).children(|ui| {
            render_outline_pane(ui, &mut tab, palette);
            render_page_canvas_or_text(ui, &mut tab, palette, actions);
            render_reader_workbench(ui, &mut tab, palette, actions);
        });
    });
    let search_changed = tab.search_query != prev_search;
    let search_query = tab.search_query.clone();
    let tab_id = tab.id.clone();
    state.reader_tabs[pos] = tab;
    if search_changed {
        actions.push(UiAction::Reader(ReaderAction::SearchInPage { tab_id, query: search_query }));
    }
}

/// 缺少 `pdfium.dll` 降级运行时在工具栏下方显式提示，绝不静默伪造黑块。
fn render_pdfium_notice_if_missing(ui: &mut Ui<'_>, tab: &ReaderTabView, palette: &UiPalette) {
    let Some(notice) = &tab.pdfium_notice else { return };
    ui.row().w_fill().px(10).py(5).gap(6).items_center().rounded(8).bg(palette.amber_soft).children(|ui| {
        ui.icon(IconName::Warning).size(14).text_color(palette.amber_text);
        ui.text(notice).text_sm().text_color(palette.amber_text);
    });
}

/// 渲染阅读器顶部工具栏（缩放、翻页/跳页、划词/识公式模式切换、图文/纯文本与 OCR）。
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
        ui.spacer();
        ui.text_input(&mut tab.search_query).icon(IconName::Search).placeholder("文内检索…").w(118).small();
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
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: tab.page_index }));
    }
    let jump_resp = ui.text_input(&mut tab.page_jump_input).w(38).small().response();
    ui.text(format_args!("/ {}", tab.page_count.max(1))).text_sm().muted().tabular_nums(true);
    let jump_click = ui.button("跳").ghost().small().clicked();
    if (jump_resp.submitted() || jump_click) && let Ok(page) = tab.page_jump_input.trim().parse::<usize>() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: page }));
    }
    if ui.button("下页").icon(IconName::ChevronRight).icon_only().outline().small().disabled(tab.page_index + 1 >= tab.page_count.max(1)).tooltip("下一页").clicked() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: tab.page_index + 2 }));
    }
}

/// 渲染「划词选字 / 框选识公式」交互模式开关、图文/纯文本切换与 OCR 按钮。
fn render_tool_and_view_controls(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let mut tool = usize::from(tab.tool_mode == ReaderToolMode::FormulaCrop);
    if ui.segmented(&mut tool).small().children(|g| {
        g.item(0, "划词选字");
        g.item(1, "框选识公式");
    }) {
        tab.tool_mode = if tool == 1 { ReaderToolMode::FormulaCrop } else { ReaderToolMode::TextSelect };
        tab.drag_anchor_norm = None;
        tab.drag_current_norm = None;
    }
    let mut mode = usize::from(!tab.bitmap_mode);
    if ui.segmented(&mut mode).small().children(|g| {
        g.item(0, "图文");
        g.item(1, "纯文本");
    }) {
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

/// 渲染中央阅读纸面：真实 PDFium 高清位图 + 鼠标拖拽划词/批注叠层，或纯文本选词视图。
fn render_page_canvas_or_text(
    ui: &mut Ui<'_>,
    tab: &mut ReaderTabView,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.scroll().fill().p(10).gap(10).children(|ui| {
        if tab.bitmap_mode && let Some(bitmap) = tab.page_bitmap.clone() {
            let (bw, bh) = bitmap.size();
            let scale = f32::from(tab.zoom_pct) / 100.0;
            let disp_w = (540.0 * scale).clamp(280.0, 1280.0);
            let disp_h = disp_w * (bh.max(1) as f32) / (bw.max(1) as f32);
            let mode_hint = match tab.tool_mode {
                ReaderToolMode::TextSelect => "拖动划词选字",
                ReaderToolMode::FormulaCrop => "拖动框选识公式/识图",
            };
            ui.column().w_fill().items_center().gap(8).children(|ui| {
                ui.column().p(6).gap(4).rounded(8).bg(cpui::Color::hex(0xffffff)).border(1, border).shadow_sm().children(|ui| {
                    reader_canvas::render_interactive_pdf_page(ui, tab, &bitmap, disp_w, disp_h, actions);
                    ui.text(format_args!(
                        "第 {} / {} 页 · PDFium {}×{} · {}% · {mode_hint}",
                        tab.page_index + 1, tab.page_count.max(1), bw, bh, tab.zoom_pct
                    )).text_sm().muted();
                });
            });
        } else {
            render_text_selection_sheet(ui, tab, palette, border);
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
            ui.text("本页暂无文本层，可点击上方「OCR」识别正文。").muted();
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
