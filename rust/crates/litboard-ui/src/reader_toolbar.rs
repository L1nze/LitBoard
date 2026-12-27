//! 组织 PDF 翻页、缩放、选择、查找与次级显示操作。

use super::apply_zoom_preview;
use crate::reader_types::{ReaderAction, ReaderTabView, ReaderToolMode};
use crate::{UiAction, UiPalette};
use cpui::{IconName, Theme, Ui};

/// 在窄窗格按工具组换行并保留输入焦点。
pub(super) fn render(ui: &mut Ui<'_>, tab: &mut ReaderTabView, p: &UiPalette, actions: &mut Vec<UiAction>, focus_search: bool) -> bool {
    let width = ui.available_width();
    let compact = width < 650.0;
    let border = ui.theme().border;
    ui.row().w_fill().flex_wrap().px(6).py(4).gap(4).items_center().rounded(7).bg(p.card_bg).border(1, border).children(|ui| {
        let page_focused = page_controls(ui, tab, p, actions);
        zoom_controls(ui, tab, p, actions);
        selection_controls(ui, tab, p, width);
        let search_focused = search_field(ui, tab, p, compact, focus_search);
        ocr_controls(ui, tab, p, actions);
        view_menu(ui, tab, p, actions, compact);
        let library = p.t("返回库", "Return to library");
        if ui.button(library).icon(IconName::ArrowLeft).icon_only().ghost().small().tooltip(library).clicked() {
            actions.push(UiAction::SelectTab(None));
        }
        page_focused || search_focused
    })
}

/// 允许目录切换、逐页翻阅和直接跳页。
fn page_controls(ui: &mut Ui<'_>, tab: &mut ReaderTabView, p: &UiPalette, actions: &mut Vec<UiAction>) -> bool {
    ui.row().gap(2).items_center().children(|ui| {
        let contents = p.t("目录", "Contents");
        if ui.button(contents).icon(IconName::ListTree).icon_only().ghost().small().tooltip(contents).clicked() {
            tab.pdf_outline_open = !tab.pdf_outline_open;
        }
        page_step(ui, tab, p, actions, false);
        let page = ui.text_input(&mut tab.page_jump_input).w(35).small().aria_label(p.t("页码", "Page number")).response();
        ui.text(format_args!("/ {}", tab.page_count.max(1))).text_sm().muted().tabular_nums(true);
        let jump = p.t("跳页", "Go to page");
        let go = ui.button(p.t("跳", "Go")).aria_label(jump).tooltip(jump).ghost().small().clicked();
        if (page.submitted() || go) && let Ok(page) = tab.page_jump_input.trim().parse::<usize>() {
            actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: page }));
        }
        page_step(ui, tab, p, actions, true);
        page.focused() || page.lost_focus()
    })
}

/// 在有效范围内翻到相邻页。
fn page_step(ui: &mut Ui<'_>, tab: &ReaderTabView, p: &UiPalette, actions: &mut Vec<UiAction>, next: bool) {
    let (icon, label, tip, page) = if next {
        (IconName::ChevronRight, p.t("下页", "Next"), p.t("下一页 (→ / PageDown)", "Next page (→ / PageDown)"), tab.page_index + 2)
    } else {
        (IconName::ChevronLeft, p.t("上页", "Previous"), p.t("上一页 (← / PageUp)", "Previous page (← / PageUp)"), tab.page_index)
    };
    if ui.button(label).icon(icon).icon_only().ghost().small().tooltip(tip).disabled(!(1..=tab.page_count).contains(&page)).clicked() {
        actions.push(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab.id.clone(), page_1based: page }));
    }
}

/// 缩放百分比也是唯一的适合宽度按钮。
fn zoom_controls(ui: &mut Ui<'_>, tab: &mut ReaderTabView, p: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().gap(2).items_center().children(|ui| {
        let minus = ui.button(p.t("缩小", "Zoom out")).icon(IconName::ZoomOut).icon_only().ghost().small()
            .disabled(tab.zoom_pct <= 50).tooltip(p.t("缩小画面 (- / Ctrl+滚轮)", "Zoom out (- / Ctrl+scroll)"));
        if minus.clicked() { apply_zoom_preview(ui, tab, tab.zoom_pct.saturating_sub(20).max(50)); }
        let fit = p.t("适合宽度", "Fit width");
        if ui.button(format!("{}%", tab.zoom_pct)).small().aria_label(fit)
            .tooltip(p.t("适合阅读区宽度 (0 / Ctrl+0)", "Fit reading pane width (0 / Ctrl+0)")).clicked() {
            actions.push(UiAction::Reader(ReaderAction::FitWidth { tab_id: tab.id.clone() }));
        }
        let plus = ui.button(p.t("放大", "Zoom in")).icon(IconName::ZoomIn).icon_only().ghost().small()
            .disabled(tab.zoom_pct >= 300).tooltip(p.t("放大画面 (+ / Ctrl+滚轮)", "Zoom in (+ / Ctrl+scroll)"));
        if plus.clicked() { apply_zoom_preview(ui, tab, (tab.zoom_pct + 20).min(300)); }
    });
}

/// 即时切换划词和公式框选模式。
fn selection_controls(ui: &mut Ui<'_>, tab: &mut ReaderTabView, p: &UiPalette, width: f32) {
    let mut tool = tab.tool_mode;
    let theme = Theme { motion: 0.0, ..ui.theme() };
    let changed = ui.with_theme(theme, |ui| {
        ui.segmented(&mut tool).small().aria_label(p.t("选区工具", "Selection tools")).children(|g| {
            g.item(ReaderToolMode::TextSelect, p.t("划词", "Select")).icon(IconName::Text)
                .aria_label(p.t("划词选字", "Select text")).when(width < 510.0, |item| item.icon_only())
                .tooltip(p.t("划词选字", "Select text"));
            g.item(ReaderToolMode::FormulaCrop, p.t("公式", "Formula")).icon(IconName::Sigma)
                .aria_label(p.t("框选识公式", "Select formula area")).when(width < 650.0, |item| item.icon_only())
                .tooltip(p.t("框选识公式", "Select formula area"));
        })
    });
    if changed {
        tab.tool_mode = tool;
        (tab.drag_page_index, tab.drag_anchor_norm, tab.drag_current_norm) = (None, None, None);
    }
}

/// 保留查找快捷键及文本框焦点。
fn search_field(ui: &mut Ui<'_>, tab: &mut ReaderTabView, p: &UiPalette, compact: bool, focus: bool) -> bool {
    let resp = ui.text_input(&mut tab.search_query).icon(IconName::Search)
        .placeholder(p.t("查找…", "Find…")).aria_label(p.t("文内检索", "Find in document"))
        .w(if compact { 96 } else { 128 }).small().response();
    if focus { ui.focus(&resp); }
    resp.focused() || resp.lost_focus()
}

/// 始终展示 OCR 操作或当前进度与取消。
fn ocr_controls(ui: &mut Ui<'_>, tab: &ReaderTabView, p: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().gap(3).items_center().children(|ui| {
        if tab.ocr_running {
            ui.text(format_args!("OCR {}%", tab.ocr_progress_pct)).text_sm().text_color(p.amber_text).tabular_nums(true);
            let cancel = p.t("取消 OCR", "Cancel OCR");
            if ui.button(cancel).icon(IconName::Close).icon_only().danger().small().tooltip(cancel).clicked() {
                actions.push(UiAction::Reader(ReaderAction::CancelOcr { tab_id: tab.id.clone() }));
            }
        } else if ui.button("OCR").icon(IconName::Sparkle).ghost().small()
            .tooltip(p.t("识别当前页并写入全文检索", "Recognize this page and index its text")).clicked() {
            actions.push(UiAction::Reader(ReaderAction::RunOcr { tab_id: tab.id.clone(), full_document: false }));
        }
    });
}

/// 将次级显示项和外部打开收进菜单。
fn view_menu(ui: &mut Ui<'_>, tab: &ReaderTabView, p: &UiPalette, actions: &mut Vec<UiAction>, compact: bool) {
    ui.key("reader-view-menu", |ui| {
        let label = p.t("显示选项", "View options");
        let trigger = ui.button(p.t("显示", "View")).when(!compact, |button| button.icon(IconName::Settings))
            .small().ghost().aria_label(label).tooltip(label).response();
        ui.dropdown_menu(&trigger).children(|ui| {
            view_mode_items(ui, tab, p, actions);
            ui.menu_separator();
            view_adjustment_items(ui, tab, p, actions);
            ui.menu_separator();
            if ui.menu_item(p.t("外部打开", "Open externally")).icon(IconName::ExternalLink).clicked() {
                actions.push(UiAction::Reader(ReaderAction::OpenExternalReader { tab_id: tab.id.clone() }));
            }
        });
    });
}

/// 用勾选状态显示当前纸面和页面布局。
fn view_mode_items(ui: &mut Ui<'_>, tab: &ReaderTabView, p: &UiPalette, actions: &mut Vec<UiAction>) {
    for (bitmap_mode, mode) in [(true, p.t("图文", "Page layout")), (false, p.t("纯文本", "Text only"))] {
        if ui.menu_item(mode).checked(tab.bitmap_mode == bitmap_mode).clicked() && tab.bitmap_mode != bitmap_mode {
            actions.push(UiAction::Reader(ReaderAction::ToggleViewMode { tab_id: tab.id.clone(), bitmap_mode }));
        }
    }
    for (spread, layout) in [(false, p.t("单页", "Single page")), (true, p.t("双页并排", "Two-page spread"))] {
        if ui.menu_item(layout).checked(tab.spread_two_page == spread).clicked() && tab.spread_two_page != spread {
            actions.push(UiAction::Reader(ReaderAction::ToggleSpreadMode { tab_id: tab.id.clone() }));
        }
    }
}

/// 保留页面旋转与纸色切换动作。
fn view_adjustment_items(ui: &mut Ui<'_>, tab: &ReaderTabView, p: &UiPalette, actions: &mut Vec<UiAction>) {
    use crate::reader_types::ReaderPaperTheme::*;
    let theme = p.t(tab.paper_theme.label(), match tab.paper_theme { Original => "Original", Sepia => "Sepia", NightInvert => "Night" });
    let caption = p.t("切换阅读底色", "Change paper theme");
    if ui.menu_item(format!("{caption} · {theme}")).icon(IconName::Sun).clicked() {
        actions.push(UiAction::Reader(ReaderAction::CyclePaperTheme { tab_id: tab.id.clone() }));
    }
    if ui.menu_item(p.t("顺时针旋转 90°", "Rotate clockwise 90°")).icon(IconName::Refresh).clicked() {
        actions.push(UiAction::Reader(ReaderAction::RotateClockwise { tab_id: tab.id.clone() }));
    }
}
