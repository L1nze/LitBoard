//! 在结果上方紧凑显示全库指标及可筛选的发表年份。

#[path = "stats_year_chart.rs"]
mod year_chart;

use crate::{UiAction, UiPalette, UiViewState};
use cpui::{IconName, Ui};

/// 根据可用宽度收紧统计区并保留年份图。
pub(crate) fn render_stats_row(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if state.stats.total_active == 0 { return; }
    if state.stats_collapsed {
        render_collapsed_strip(ui, state, palette);
        return;
    }
    let bump = f32::from(state.settings.font_scale_pct.saturating_sub(100));
    let compact = ui.available_width() < 635.0 + 2.5 * bump;
    let rim = palette.gridline.alpha(0.45);
    ui.column().w_fill().rounded(7).px(10).py(5).gap(4).bg(palette.glass_panel).children(|ui| {
        if compact {
            render_counts(ui, state, palette, actions, true);
            ui.row().w_fill().h(1).bg(rim);
            render_year_chart_tile(ui, state, palette, actions, true);
        } else {
            ui.row().w_fill().gap(12).items_center().children(|ui| {
                render_counts(ui, state, palette, actions, false);
                ui.row().w(1).h(36).bg(rim);
                render_year_chart_tile(ui, state, palette, actions, false);
            });
        }
    });
}

/// 让文献数量、覆盖率和完整度共用一条指标栏。
fn render_counts(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, compact: bool) {
    let stats = &state.stats;
    let added = format!("{} +{}", palette.t("近 30 天", "Last 30 days"), stats.added_last_30_days);
    let local = format!("{} / {}", stats.local_pdf_count, stats.total_active);
    let papers = (palette.t("文献", "Papers"), stats.total_active.to_string(), added);
    let pdf = (palette.t("本地 PDF", "Local PDFs"), format!("{}%", stats.pdf_coverage_pct), local);
    if compact {
        ui.flow().w_fill().gap_x(10).gap_y(3).items_center().children(|ui| {
            metric(ui, palette, papers);
            metric(ui, palette, pdf);
            metadata_metric(ui, state, palette, actions, false);
        });
    } else {
        ui.row().w(342).gap(9).items_start().children(|ui| {
            metric_wide(ui, palette, papers);
            metric_wide(ui, palette, pdf);
            metadata_metric(ui, state, palette, actions, true);
        });
    }
}

/// 显示指标值，悬停可看补充数据。
fn metric(ui: &mut Ui<'_>, palette: &UiPalette, (label, value, detail): (&str, String, String)) {
    let (_, item) = ui.row().gap(4).items_center().children_with_response(|ui| {
        ui.text(label).text_sm().text_color(palette.text_secondary);
        ui.text(value).text_sm().font_semibold().tabular_nums(true);
    });
    ui.tooltip(&item, detail);
}

/// 宽栏为指标值和补充数据保留各自行高。
fn metric_wide(ui: &mut Ui<'_>, palette: &UiPalette, (label, value, detail): (&str, String, String)) {
    ui.column().w_fill().gap(1).children(|ui| {
        ui.text(label).text_sm().text_color(palette.text_secondary);
        ui.text(value).text_size(19).font_semibold().tabular_nums(true);
        ui.text(detail).text_sm().text_color(palette.text_secondary).tabular_nums(true);
    });
}

/// 从完整度指标直接进入缺字段筛选。
fn metadata_metric(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, wide: bool) {
    let stats = &state.stats;
    let label = palette.t("元数据", "Metadata");
    let value = format!("{}%", stats.metadata_completeness_pct);
    let missing = [
        (stats.missing_doi_count, palette.t("缺 DOI", "No DOI"), "missing:doi"),
        (stats.missing_abstract_count, palette.t("缺摘要", "No abstract"), "missing:abstract"),
    ];
    let complete = missing.iter().all(|(count, _, _)| *count == 0);
    if wide {
        ui.column().w_fill().gap(1).children(|ui| {
            ui.text(label).text_sm().text_color(palette.text_secondary);
            ui.text(&value).text_size(19).font_semibold().tabular_nums(true);
            if complete { ui.text(palette.t("字段齐全", "Complete")).text_sm().text_color(palette.text_secondary); }
            else { metadata_menu(ui, palette.t("缺失字段", "Missing fields"), missing, actions); }
        });
        return;
    }
    if complete { metric(ui, palette, (label, value, palette.t("字段齐全", "Complete").into())); }
    else { metadata_menu(ui, &format!("{label} {value}"), missing, actions); }
}

/// 展开缺字段统计并启动对应检索。
fn metadata_menu(ui: &mut Ui<'_>, label: &str, missing: [(usize, &str, &str); 2], actions: &mut Vec<UiAction>) {
    ui.key("library-missing-metadata", |ui| {
        let button = ui.button(label).icon_end(IconName::ChevronDown).ghost().small().response();
        ui.dropdown_menu(&button).children(|ui| {
            for (count, item, query) in missing {
                if count > 0 && ui.menu_item(format!("{item} {count}")).clicked() {
                    actions.push(UiAction::SearchChanged(query.into()));
                }
            }
        });
    });
}

/// 显示折叠摘要并提供明确的展开入口。
fn render_collapsed_strip(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let stats = &state.stats;
    let summary = format!("{} {} · {} {}% · {} {}%", palette.t("文献", "Papers"), stats.total_active,
        palette.t("本地 PDF", "Local PDFs"), stats.pdf_coverage_pct,
        palette.t("元数据", "Metadata"), stats.metadata_completeness_pct);
    ui.row().w_fill().px(10).py(3).gap(6).items_center().rounded(7).bg(palette.glass_panel).children(|ui| {
        ui.text(&summary).w_fill().text_sm().text_color(palette.text_secondary).truncate().tooltip(&summary);
        let label = palette.t("展开统计", "Expand statistics");
        if ui.button(label).icon(IconName::ChevronRight).ghost().small().clicked() {
            state.stats_collapsed = false;
        }
    });
}

/// 保留可点击的年份柱和切换区间命令。
fn render_year_chart_tile(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, compact: bool) {
    let all = state.chart_all_years;
    let mut chart = year_chart::Chart::new(&state.stats.year_buckets, all);
    ui.column().w_fill().gap(1).children(|ui| {
        render_chart_header(ui, state, palette, actions, &chart);
        if all != state.chart_all_years {
            chart = year_chart::Chart::new(&state.stats.year_buckets, state.chart_all_years);
        }
        chart.render(ui, state.selected_year, palette, actions, if compact { 29 } else { 34 });
    });
}

/// 在图表标题行显示当前年份和区间控制。
fn render_chart_header(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, chart: &year_chart::Chart) {
    let label = palette.t("发表年份分布", "Publications by year");
    let summary = chart.peak().map(|(yr, count)| format!("{} {yr} ({count})", palette.t("峰值", "Peak")));
    ui.row().w_fill().gap(5).items_center().children(|ui| {
        ui.text(label).w_fill().text_sm().text_color(palette.text_secondary).truncate().tooltip(label);
        if let Some(peak) = summary {
            ui.text(peak).text_sm().text_color(palette.text_secondary).tabular_nums(true);
        }
        if let Some(year) = state.selected_year {
            ui.text(year).text_sm().font_semibold().text_color(palette.accent_text);
        }
        if chart.expandable() { render_year_range(ui, state, palette, actions, chart.start); }
        let collapse = palette.t("收起统计", "Collapse statistics");
        if ui.button(collapse).icon(IconName::ChevronDown).icon_only().ghost().small().tooltip(collapse).clicked() {
            state.stats_collapsed = true;
        }
    });
}

/// 切换年份区间并清除已隐藏的老年份条件。
fn render_year_range(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, start: i64) {
    let range = if state.chart_all_years { palette.t("只看近 20 年", "Last 20 years") }
        else { palette.t("查看全部年份", "All years") };
    if ui.button(range).link().small().clicked() {
        state.chart_all_years = !state.chart_all_years;
        if !state.chart_all_years && let Some(year) = state.selected_year.filter(|&y| y < start) {
            actions.push(UiAction::ToggleYearFilter(year));
        }
    }
}
