//! 文献表主行及拖动载荷渲染。

use crate::{DragPaper, center_views::{RowMenuSource, render_row_context_menu}};
use crate::governance_types::GovAction;
use crate::paper_row::{format_fulltext_badge, render_extra_cells};
use crate::state::{PaperRowView, UiAction};
use crate::theme::{UiPalette, rank_chip_colors};
use cpui::{Color, IconName, Ui};
use litboard_types::PaperId;
use std::collections::BTreeSet;

/// 渲染文献行、附件入口和右键菜单。
#[allow(clippy::too_many_arguments)]
pub(super) fn render_table_row(
    row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, palette: &UiPalette, row_resp: &cpui::Response,
    flags: (bool, bool, bool, bool), extra_cols: (bool, bool, bool, bool), visible: [bool; 8], menu: &RowMenuSource<'_>,
    drag_selection: (&BTreeSet<PaperId>, Option<&str>),
    is_expanded: bool, toggle_expand: &mut Option<PaperId>, actions: &mut Vec<UiAction>,
) {
    let (is_alt, in_trash, is_dark, checked) = flags;
    render_first_cell(row, p, palette, row_resp, (is_alt, checked, is_expanded), toggle_expand, actions);
    render_title_cell(row, p, palette, actions, |ui, actions| {
        if !in_trash {
            ui.drag_source(row_resp, || DragPaper {
                paper_ids: if drag_selection.0.contains(&p.id) { drag_selection.0.iter().cloned().collect() } else { vec![p.id.clone()] },
                source_folder: drag_selection.1.map(str::to_owned), title: p.title.clone(),
            });
        }
        render_row_context_menu(ui, row_resp, p, menu, actions);
    });
    if visible[2] { row.cell(|ui| render_status_dot(ui, &p.status, palette)); }
    if visible[3] { row.text(&p.authors).text_color(palette.text_secondary).truncate(); }
    if visible[4] { row.text(p.year.map(|y| y.to_string()).unwrap_or_default()).text_color(palette.text_secondary).tabular_nums(true); }
    if visible[5] { row.text(&p.venue).text_color(palette.text_secondary).truncate(); }
    if visible[6] { row.cell(|ui| render_rank_pill(ui, &p.journal_rank, is_dark, checked)); }
    if visible[7] { row.cell(|ui| render_rating_stars(ui, p.rating, palette)); }
    render_extra_cells(row, p, extra_cols);
}

/// 首列勾选和附件展开，批量选中的主行保留高亮。
fn render_first_cell(row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, palette: &UiPalette, row_resp: &cpui::Response,
    (is_alt, mut checked, is_expanded): (bool, bool, bool), toggle_expand: &mut Option<PaperId>, actions: &mut Vec<UiAction>) {
    let stripe_w = row_resp.rect().w.max(960.0);
    row.cell(|ui| {
        ui.row().w_fill().h(34).gap(2).items_center().children(|ui| {
            if checked || is_alt && !row_resp.hovered() {
                let stripe = palette.row_alt;
                let bg = if checked { palette.accent_soft } else { stripe.alpha(stripe.a * 0.75) };
                ui.column().absolute().left(-12).top(0).w(stripe_w).h(34).bg(bg);
            }
            if ui.checkbox(&mut checked, "").changed() {
                actions.push(UiAction::Governance(GovAction::ToggleCheckPaper(p.id.clone())));
            }
            if p.attachments.is_empty() { ui.column().w(16); }
            else if ui.button(if is_expanded { "⌄" } else { "›" }).w(16).ghost().small()
                .tooltip(palette.t("展开/收起附件列表", "Toggle files")).clicked() { *toggle_expand = Some(p.id.clone()); }
            render_pdf_badge(ui, p, palette);
        });
    });
}

/// 绘制题名和全文命中，并绑定行操作。
fn render_title_cell(row: &mut cpui::TableRow<'_, '_>, p: &PaperRowView, palette: &UiPalette, actions: &mut Vec<UiAction>,
    bind: impl FnOnce(&mut Ui<'_>, &mut Vec<UiAction>)) {
    row.cell(|ui| {
        bind(ui, actions);
        let fg = ui.theme().foreground;
        let Some(&first_page) = p.fulltext_hit_pages.first() else {
            ui.text(&p.title).font_medium().text_color(fg).truncate();
            return;
        };
        let badge = format_fulltext_badge(&p.fulltext_hit_pages, palette);
        let badge_max = ui.available_width() * 0.45;
        ui.row().w_fill().gap(6).items_center().overflow_hidden().children(|ui| {
            ui.text(&p.title).font_medium().text_color(fg).w_fill().truncate();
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
        ui.icon(IconName::FileText).size(14).text_color(palette.bar_fill);
    } else if p.has_online_link {
        ui.icon(IconName::Globe).size(13).text_color(palette.accent_text);
    } else {
        ui.text("—").text_sm().muted();
    }
}

/// 显示阅读状态。
fn render_status_dot(ui: &mut Ui<'_>, status: &str, palette: &UiPalette) {
    let reading = status == "reading";
    let dot_color = if reading { palette.bar_fill } else { ui.theme().muted_foreground };
    let label = if reading { palette.t("在读", "Reading") } else { palette.t("未读", "Unread") };
    ui.row().gap(5).items_center().children(|ui| {
        ui.column().w(7).h(7).rounded(999).bg(dot_color);
        ui.text(label).text_sm().text_color(palette.text_secondary);
    });
}

/// 显示期刊分区，悬停时再格式化提示。
fn render_rank_pill(ui: &mut Ui<'_>, rank: &str, is_dark: bool, checked: bool) {
    let mut tokens = rank.split(" | ").map(str::trim).filter(|s| !s.is_empty()).peekable();
    if tokens.peek().is_none() { ui.text("—").text_sm().muted(); return; }
    let has_non_if = tokens.clone().filter(|t| !t.starts_with("IF ")).nth(1).is_some();
    let limit = if ui.window_size().0 < 1380.0 { 2 } else { 3 };
    let (text_tone, tone_mix) = if is_dark {
        (Color::hex(0xffffff), if checked { 0.40 } else { 0.12 })
    } else {
        (Color::hex(0x000000), if checked { 0.30 } else { 0.24 })
    };
    let (_, resp) = ui.row().gap(2).items_center().children_with_response(|ui| {
        for chip in tokens.filter(|t| !(has_non_if && t.starts_with("IF "))).take(limit) {
            let (bg, border, fg) = rank_chip_colors(chip, is_dark);
            let bg = bg.alpha(bg.a * 0.75);
            let fg = fg.mix(text_tone, tone_mix);
            ui.row().px(4).py(1).rounded(4).bg(bg).border(1, border).children(|ui| {
                ui.text(chip).text_size(10).text_color(fg).font_semibold();
            });
        }
    });
    if resp.hovered() { ui.tooltip(&resp, rank.replace(" | ", " · ")); }
}

/// 渲染 5 级星级评分文本（零堆分配常量查找表）。
fn render_rating_stars(ui: &mut Ui<'_>, rating: u8, palette: &UiPalette) {
    const STARS: [&str; 6] = ["☆☆☆☆☆", "★☆☆☆☆", "★★☆☆☆", "★★★☆☆", "★★★★☆", "★★★★★"];
    let filled = rating.min(5) as usize;
    let color = if filled > 0 { palette.amber_text } else { ui.theme().muted_foreground };
    ui.text(STARS[filled]).text_sm().text_color(color);
}
