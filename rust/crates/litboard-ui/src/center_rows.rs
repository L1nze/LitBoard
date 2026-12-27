//! 文献表主行及拖动载荷渲染。

use crate::{DragPaper, center_views::{RowMenuSource, render_row_context_menu}};
use crate::governance_types::GovAction;
use crate::paper_row::{format_fulltext_badge, render_extra_cells};
use crate::state::{PaperRowView, UiAction};
use crate::theme::{UiPalette, rank_chip_colors};
use cpui::{Font, IconName, Ui};
use litboard_types::PaperId;
use std::collections::BTreeSet;

const FIRST_CELL_GAP: f32 = 3.0;

/// 为原生勾选框、展开按钮和附件标识留宽。
pub(super) fn first_column_width(ui: &Ui<'_>) -> f32 {
    let theme = ui.theme();
    let checkbox = theme.font_size + 10.0;
    checkbox + theme.control_height_sm + 2.0 * FIRST_CELL_GAP + 16.0
}

/// 渲染文献行、附件入口和右键菜单。
#[allow(clippy::too_many_arguments)]
pub(super) fn render_table_row(
    row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, palette: &UiPalette, row_resp: &cpui::Response,
    flags: (bool, bool, bool, bool, bool), extra_cols: (bool, bool, bool, bool), visible: [bool; 8], menu: &RowMenuSource<'_>,
    drag_selection: (&BTreeSet<PaperId>, Option<&str>),
    is_expanded: bool, toggle_expand: &mut Option<PaperId>, actions: &mut Vec<UiAction>,
) {
    let (is_alt, in_trash, is_dark, checked, focused) = flags;
    let hovered = row_resp.hovered();
    render_first_cell(row, p, palette, row_resp, (is_alt, checked, is_expanded), toggle_expand, actions);
    render_title_cell(row, p, palette, hovered, actions, |ui, actions| {
        if !in_trash {
            ui.drag_source(row_resp, || DragPaper {
                paper_ids: if drag_selection.0.contains(&p.id) { drag_selection.0.iter().cloned().collect() } else { vec![p.id.clone()] },
                source_folder: drag_selection.1.map(str::to_owned), title: p.title.clone(),
            });
        }
        render_row_context_menu(ui, row_resp, p, menu, actions);
    });
    if visible[2] { row.cell(|ui| render_status_dot(ui, &p.status, palette)); }
    if visible[3] { row.cell(|ui| render_authors(ui, p, palette, hovered)); }
    if visible[4] { row.text(p.year.map(|y| y.to_string()).unwrap_or_default()).text_color(palette.text_secondary).tabular_nums(true); }
    if visible[5] { row.text(&p.venue).text_color(palette.text_secondary).truncate().when(hovered, |text| text.tooltip(&p.venue)); }
    if visible[6] { row.cell(|ui| render_rank_pill(ui, &p.journal_rank, palette, is_dark, checked || focused)); }
    if visible[7] { row.cell(|ui| render_rating_stars(ui, p.rating, palette)); }
    render_extra_cells(row, p, extra_cols);
}

/// 首列勾选和附件展开，批量选中的主行保留高亮。
fn render_first_cell(row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, palette: &UiPalette, row_resp: &cpui::Response,
    (is_alt, mut checked, is_expanded): (bool, bool, bool), toggle_expand: &mut Option<PaperId>, actions: &mut Vec<UiAction>) {
    let stripe_w = row_resp.rect().w.max(1.0);
    row.cell(|ui| {
        ui.row().w_fill().h(34).gap(FIRST_CELL_GAP).items_center().children(|ui| {
            if checked || is_alt && !row_resp.hovered() {
                let stripe = palette.row_alt;
                let bg = if checked { palette.accent_soft } else { stripe.alpha(stripe.a * 0.27) };
                ui.column().absolute().left(-12).top(0).w(stripe_w).h(34).bg(bg);
            }
            if ui.checkbox(&mut checked, "").changed() {
                actions.push(UiAction::Governance(GovAction::ToggleCheckPaper(p.id.clone())));
            }
            render_expand_button(ui, p, palette, is_expanded, toggle_expand);
            render_pdf_badge(ui, p, palette);
        });
    });
}

/// 保持附件箭头和图标在行内对齐。
fn render_expand_button(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette, expanded: bool, toggle: &mut Option<PaperId>) {
    if paper.attachments.is_empty() {
        let width = ui.theme().control_height_sm;
        ui.column().w(width);
        return;
    }
    let label = palette.t("展开/收起附件列表", "Toggle files");
    let icon = if expanded { IconName::ChevronDown } else { IconName::ChevronRight };
    if ui.button(label).icon(icon).icon_only().ghost().small().tooltip(label).clicked() {
        *toggle = Some(paper.id.clone());
    }
}

/// 绘制题名和全文命中，并绑定行操作。
fn render_title_cell(row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, palette: &UiPalette, hovered: bool, actions: &mut Vec<UiAction>,
    bind: impl FnOnce(&mut Ui<'_>, &mut Vec<UiAction>)) {
    row.cell(|ui| {
        bind(ui, actions);
        let fg = ui.theme().foreground;
        let Some(&first_page) = p.fulltext_hit_pages.first() else {
            ui.text(&p.title).font_medium().text_color(fg).w_fill().truncate().when(hovered, |text| text.tooltip(&p.title));
            return;
        };
        let badge = format_fulltext_badge(&p.fulltext_hit_pages, palette);
        let badge_max = ui.available_width() * 0.45;
        ui.row().w_fill().gap(6).items_center().overflow_hidden().children(|ui| {
            ui.text(&p.title).font_medium().text_color(fg).w_fill().truncate().when(hovered, |text| text.tooltip(&p.title));
            let (_, pill) = ui.row().max_w(badge_max).px(6).py(1).rounded(999).bg(palette.accent_soft).children_with_response(|ui| {
                ui.text(&badge).text_size(11).text_color(palette.accent_text).font_semibold().truncate();
            });
            if pill.clicked() {
                actions.push(UiAction::OpenPaperAtPage { paper_id: p.id.clone(), page_index: first_page.saturating_sub(1) });
            } else if pill.hovered() {
                ui.tooltip(&pill, &badge);
            }
        });
    });
}

/// 渲染 PDF 本地/在线图标状态（严格对齐发布版 `.attachment-state`）。
fn render_pdf_badge(ui: &mut Ui<'_>, p: &PaperRowView, palette: &UiPalette) {
    if p.has_local_pdf {
        ui.icon(IconName::FileText).size(14).text_color(palette.bar_fill)
            .aria_label(palette.t("本地 PDF", "Local PDF"));
    } else if p.has_online_link {
        ui.icon(IconName::Globe).size(13).text_color(palette.text_secondary)
            .aria_label(palette.t("在线来源", "Online source"));
    } else {
        ui.text("—").text_sm().muted();
    }
}

/// 显示阅读状态。
fn render_status_dot(ui: &mut Ui<'_>, status: &str, palette: &UiPalette) {
    let reading = status == "reading";
    let dot_color = if reading { palette.bar_fill } else { ui.theme().muted_foreground };
    let label = if reading { palette.t("在读", "Reading") } else { palette.t("未读", "Unread") };
    let font = Font::ui(ui.theme().font_size_sm);
    let widest = palette.t("未读", "Reading");
    let required = (ui.font_system().measure(font, widest) + 18.0).max(54.0);
    let compact = ui.available_width() < required;
    let glyph = if reading { "●" } else { "○" };
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text(glyph).text_size(11).text_color(dot_color).aria_label(label).tooltip(label);
        if !compact { ui.text(label).text_sm().text_color(palette.text_secondary); }
    });
}

/// 窄列优先呈现首位作者，完整作者可悬停查看。
fn render_authors(ui: &mut Ui<'_>, paper: &PaperRowView, palette: &UiPalette, hovered: bool) {
    let label = if ui.available_width() < 72.0 {
        paper.author_input.split(';').next().filter(|name| !name.trim().is_empty()).unwrap_or(&paper.authors).trim()
    } else { &paper.authors };
    ui.text(label).w_fill().truncate().text_color(palette.text_secondary).when(hovered, |text| text.tooltip(&paper.authors));
}

/// 显示期刊分区，悬停时再格式化提示。
fn render_rank_pill(ui: &mut Ui<'_>, rank: &str, palette: &UiPalette, is_dark: bool, selected: bool) {
    let tokens = rank.split(" | ").map(str::trim).filter(|s| !s.is_empty());
    let first = tokens.clone().next();
    let compact = ui.available_width() < 82.0;
    let primary = if compact { tokens.clone().find(|chip| chip.starts_with("JCR ")).or(first) } else { first };
    let base = if selected { ui.theme().foreground } else { palette.text_secondary };
    let Some(primary) = primary else { ui.text("—").text_sm().muted(); return; };
    let (_, resp) = ui.row().w_fill().gap(4).items_center().children_with_response(|ui| {
        let (_, _, hue) = rank_chip_colors(primary, is_dark);
        ui.text(primary).text_sm().font_semibold().text_color(base.mix(hue, 0.22));
        if !compact && let Some(next) = tokens.filter(|t| *t != primary && !t.starts_with("IF ")).max_by_key(|t| t.starts_with("JCR ")) {
            ui.text(next).text_sm().text_color(base);
        }
    });
    if resp.hovered() { ui.tooltip(&resp, rank.replace(" | ", " · ")); }
}

/// 以实心星和数字区分个人评分。
fn render_rating_stars(ui: &mut Ui<'_>, rating: u8, palette: &UiPalette) {
    if rating == 0 { return; }
    ui.text(format_args!("★ {}", rating.min(5))).text_sm().tabular_nums(true).text_color(palette.text_secondary);
}
