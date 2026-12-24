//! 自适应文献统计、折叠摘要和发表年份图。

#[path = "stats_year_chart.rs"]
mod year_chart;

use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Sizing, Style, Ui};

/// 按中栏宽度排列四项统计。
pub(crate) fn render_stats_row(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    if state.stats_collapsed {
        render_collapsed_strip(ui, state, palette);
        return;
    }
    let width = ui.available_width();
    let stacked = width < 580.0;
    let wide = width >= 800.0;
    let strip = if stacked { Style::column() } else { Style::row().items_stretch() };
    ui.container(strip.w_fill().rounded(12).bg(palette.glass_panel).border(1, palette.glass_rim)).children(|ui| {
        if stacked {
            ui.row().w_fill().items_stretch().children(|ui| render_counts(ui, state, palette, actions, [Sizing::FILL; 3], false));
            ui.row().w_fill().h(1).bg(palette.glass_rim);
        } else {
            let widths = if wide { [164., 144., 196.] } else { [122., 100., 158.] };
            render_counts(ui, state, palette, actions, widths.map(Sizing::Fixed), wide);
            ui.vertical_separator();
        }
        render_year_chart_tile(ui, state, palette, actions, stacked, wide);
    });
}

/// 渲染文献量、本地覆盖和完整度。
fn render_counts(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, widths: [Sizing; 3], wide: bool) {
    let tile = Style::column().px(if wide { 14 } else { 10 }).py(if wide { 10 } else { 7 }).gap(3);
    ui.container(tile.w(widths[0])).children(|ui| {
        ui.text(palette.t("文献总数", "Papers")).text_sm().text_color(palette.text_secondary);
        ui.text(state.stats.total_active).text_size(20).font_bold().tabular_nums(true);
        ui.text(format_args!("{} +{}", palette.t("近 30 天", "Last 30 days"), state.stats.added_last_30_days))
            .text_sm().text_color(palette.text_secondary);
    });
    ui.container(tile.w(widths[1])).children(|ui| {
        let coverage = if wide { palette.t("本地 PDF 覆盖", "Local PDFs") } else { palette.t("本地 PDF", "Local PDFs") };
        ui.text(coverage).text_sm().text_color(palette.text_secondary);
        ui.text(format_args!("{}%", state.stats.pdf_coverage_pct)).text_size(20).font_bold().tabular_nums(true);
        ui.text(format_args!("{} {} / {}", palette.t("本地", "Local"), state.stats.local_pdf_count,
            state.stats.total_active)).text_sm().text_color(palette.text_secondary);
    });
    ui.container(tile.w(widths[2])).children(|ui| render_completeness(ui, state, palette, actions));
}

/// 渲染可点击的缺字段统计。
fn render_completeness(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.text(palette.t("元数据完整度", "Metadata")).text_sm().text_color(palette.text_secondary);
    ui.text(format_args!("{}%", state.stats.metadata_completeness_pct)).text_size(20).font_bold().tabular_nums(true);
    ui.flow().w_fill().gap(4).items_center().children(|ui| {
        for (count, label, query) in [
            (state.stats.missing_doi_count, palette.t("缺 DOI", "No DOI"), "missing:doi"),
            (state.stats.missing_abstract_count, palette.t("缺摘要", "No abstract"), "missing:abstract"),
        ] {
            if count > 0 && ui.button(format!("{label} {count}")).link().small().clicked() {
                actions.push(UiAction::SearchChanged(query.into()));
            }
        }
        if state.stats.missing_doi_count == 0 && state.stats.missing_abstract_count == 0 {
            ui.text(palette.t("字段齐全", "Complete")).text_sm().text_color(palette.green_text);
        }
    });
}

/// 生成双语折叠摘要及展开入口。
fn render_collapsed_strip(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    let summary = format!("{} {} · {} {}% · {} {}%", palette.t("文献", "Papers"), state.stats.total_active,
        palette.t("本地 PDF", "Local PDFs"), state.stats.pdf_coverage_pct,
        palette.t("元数据完整度", "Metadata"), state.stats.metadata_completeness_pct);
    let summary = format!("{summary} · {} +{}", palette.t("近 30 天", "Last 30 days"), state.stats.added_last_30_days);
    let chart = year_chart::Chart::new(&state.stats.year_buckets, state.chart_all_years);
    let peak = peak_year(&chart, palette);
    let summary = if peak.is_empty() { summary } else { format!("{summary} · {peak}") };
    ui.row().w_fill().px(12).py(6).gap(8).items_center().rounded(10).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.icon(IconName::ChevronRight).size(13).text_color(palette.text_secondary);
        ui.text(&summary).w_fill().text_sm().text_color(palette.text_secondary)
            .truncate().tooltip(&summary);
        if ui.button(palette.t("展开统计", "Expand statistics")).ghost().small().clicked() {
            state.stats_collapsed = false;
        }
    });
}

/// 渲染年份标题、选项与交互图。
fn render_year_chart_tile(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>, stacked: bool, wide: bool) {
    let all = state.chart_all_years;
    let mut chart = year_chart::Chart::new(&state.stats.year_buckets, all);
    ui.column().w_fill().px(if wide { 14 } else { 10 }).py(if wide { 8 } else { 4 }).gap(3).children(|ui| {
        render_chart_header(ui, state, palette, stacked, wide, &chart, actions);
        if all != state.chart_all_years {
            chart = year_chart::Chart::new(&state.stats.year_buckets, state.chart_all_years);
        }
        chart.render(ui, state.selected_year, palette, actions);
    });
}

/// 给峰值和年份范围按钮各留足空间。
fn render_chart_header(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, stacked: bool, wide: bool, chart: &year_chart::Chart, actions: &mut Vec<UiAction>) {
    let title = palette.t("发表年份分布", "Publications by year");
    let peak = peak_year(chart, palette);
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(title).w_fill().text_sm().font_semibold();
        if stacked { render_year_range(ui, state, palette, &peak, wide, chart, actions); }
        let collapse = palette.t("收起统计", "Collapse statistics");
        if ui.button(collapse).icon(IconName::ChevronDown).icon_only().ghost().small().tooltip(collapse).clicked() {
            state.stats_collapsed = true;
        }
    });
    if !stacked {
        ui.flow().w_fill().gap(4).items_center().children(|ui| {
            render_year_range(ui, state, palette, &peak, wide, chart, actions);
        });
    }
}

/// 格式化分布峰值年份和文献数。
fn peak_year(chart: &year_chart::Chart, palette: &UiPalette) -> String {
    chart.peak().map_or_else(String::new, |(yr, count)| {
        format!("{} {yr} ({count})", palette.t("峰值", "Peak"))
    })
}

/// 显示峰值并切换年份范围。
fn render_year_range(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, peak: &str, wide: bool, chart: &year_chart::Chart, actions: &mut Vec<UiAction>) {
    if !peak.is_empty() {
        ui.text(peak).text_size(11).text_color(palette.text_secondary);
    }
    if !chart.expandable() { return; }
    if wide { ui.spacer(); }
    let range = if state.chart_all_years { palette.t("只看近 20 年", "Last 20 years") }
        else if wide { palette.t("查看全部年份", "All years") } else { palette.t("全部年份", "All years") };
    if ui.button(range).link().small().clicked() {
        state.chart_all_years = !state.chart_all_years;
        if !state.chart_all_years && let Some(year) = state.selected_year.filter(|&y| y < chart.start) {
            actions.push(UiAction::ToggleYearFilter(year));
        }
    }
}
