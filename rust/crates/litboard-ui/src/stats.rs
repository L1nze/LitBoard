//! 顶部可收起学术统计条与交互式发表年份柱状图（严格对齐 Electron `.stats-summary` 一体化条带设计）。

use crate::state::{UiAction, UiViewState};
use crate::state_types::YearBucketView;
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, Font, IconName, Rect, Sizing, Ui};

/// 渲染统计面板（收起时折叠为单行摘要条，展开时呈 Electron 风格一体化四段统计条）。
pub(crate) fn render_stats_row(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    if state.stats_collapsed {
        render_collapsed_strip(ui, state, palette);
        return;
    }
    ui.row()
        .w_fill()
        .items_stretch()
        .rounded(12)
        .bg(palette.glass_panel)
        .border(1, palette.glass_rim)
        .shadow(10, 2, palette.glass_shadow)
        .children(|ui| {
            render_total_tile(ui, state, palette);
            ui.vertical_separator();
            render_pdf_tile(ui, state, palette);
            ui.vertical_separator();
            render_completeness_tile(ui, state, palette, actions);
            ui.vertical_separator();
            render_year_chart_tile(ui, state, palette, actions);
        });
}

/// 渲染统计区折叠态单行摘要条。
fn render_collapsed_strip(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    let peak = state
        .stats
        .peak_year
        .map(|(y, c)| format!(" · 峰值 {y} 年 ({c} 篇)"))
        .unwrap_or_default();
    let summary = format!(
        "文献 {} 篇 · 本地 PDF {}% · 元数据完整度 {}%{}",
        state.stats.total_active,
        state.stats.pdf_coverage_pct,
        state.stats.metadata_completeness_pct,
        peak
    );
    ui.row()
        .w_fill()
        .px(12)
        .py(6)
        .gap(8)
        .items_center()
        .rounded(10)
        .bg(palette.card_bg)
        .border(1, border)
        .children(|ui| {
            ui.icon(IconName::ChevronRight).size(13).text_color(palette.text_secondary);
            ui.text(summary).text_sm().text_color(palette.text_secondary);
            ui.spacer();
            if ui.button("展开统计").ghost().small().clicked() {
                state.stats_collapsed = false;
            }
        });
}

/// 渲染第一段：文献总数（对齐 `.stats-summary .tile` 紧凑无阴影排印）。
fn render_total_tile(ui: &mut Ui<'_>, state: &UiViewState, _palette: &UiPalette) {
    ui.column().w(122).px(14).py(8).gap(2).children(|ui| {
        ui.text("文献总数").text_sm().muted();
        ui.text(state.stats.total_active).text_size(20).font_bold().tabular_nums(true);
        ui.text(format_args!("在读 {} · 未读 {}", state.stats.reading_count, state.stats.unread_count))
            .text_sm()
            .muted()
            .truncate();
    });
}

/// 渲染第二段：本地 PDF 覆盖。
fn render_pdf_tile(ui: &mut Ui<'_>, state: &UiViewState, _palette: &UiPalette) {
    ui.column().w(122).px(14).py(8).gap(2).children(|ui| {
        ui.text("本地 PDF 覆盖").text_sm().muted();
        ui.text(format_args!("{}%", state.stats.pdf_coverage_pct))
            .text_size(20)
            .font_bold()
            .tabular_nums(true);
        ui.text(format_args!("本地 {} / {} 篇", state.stats.local_pdf_count, state.stats.total_active))
            .text_sm()
            .muted();
    });
}

/// 渲染第三段：元数据完整度与缺 DOI / 缺摘要可点筛选链接。
fn render_completeness_tile(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w(148).px(14).py(8).gap(2).children(|ui| {
        ui.text("元数据完整度").text_sm().muted();
        ui.text(format_args!("{}%", state.stats.metadata_completeness_pct))
            .text_size(17)
            .font_semibold()
            .text_color(palette.text_secondary)
            .tabular_nums(true);
        ui.row().gap(8).items_center().children(|ui| {
            if state.stats.missing_doi_count > 0
                && ui.button(format!("缺 DOI {}", state.stats.missing_doi_count)).link().small().clicked()
            {
                actions.push(UiAction::SearchChanged("missing:doi".into()));
            }
            if state.stats.missing_abstract_count > 0
                && ui.button(format!("缺摘要 {}", state.stats.missing_abstract_count)).link().small().clicked()
            {
                actions.push(UiAction::SearchChanged("missing:abstract".into()));
            }
            if state.stats.missing_doi_count == 0 && state.stats.missing_abstract_count == 0 {
                ui.text("字段齐全").text_sm().text_color(palette.green_text);
            }
        });
    });
}

/// 渲染第四段：发表年份分布交互柱状图。
fn render_year_chart_tile(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().px(12).py(6).gap(3).children(|ui| {
        let buckets = visible_year_buckets(&state.stats.year_buckets, state.chart_all_years);
        render_chart_header(ui, state, palette);
        render_year_bars_canvas(ui, &buckets, state.selected_year, palette, actions);
    });
}

/// 渲染年份柱状图两行紧凑标题（严格对齐 `.stats-summary .chart-head` 网格排布）。
fn render_chart_header(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    ui.column().w_fill().gap(1).children(|ui| {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            ui.text("发表年份分布").text_sm().font_semibold().truncate();
            ui.spacer();
            if ui
                .button("收起统计")
                .icon(IconName::ChevronDown)
                .icon_only()
                .ghost()
                .small()
                .tooltip("收起统计面板")
                .clicked()
            {
                state.stats_collapsed = true;
            }
        });
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            if let Some((yr, cnt)) = state.stats.peak_year {
                ui.text(format_args!("峰值 {yr} 年（{cnt} 篇）"))
                    .text_size(11)
                    .text_color(palette.text_secondary)
                    .truncate();
            }
            ui.spacer();
            let toggle_lbl = if state.chart_all_years { "近十年" } else { "查看全部年份" };
            if ui.button(toggle_lbl).link().small().clicked() {
                state.chart_all_years = !state.chart_all_years;
            }
        });
    });
}

/// 按全部年份或近十年截取柱状图年份桶。
fn visible_year_buckets(buckets: &[YearBucketView], all_years: bool) -> Vec<YearBucketView> {
    if all_years || buckets.len() <= 10 {
        return buckets.to_vec();
    }
    buckets[buckets.len() - 10..].to_vec()
}

/// 用 CPUI Canvas 绘制紧凑 44px 年份柱状图并支持点击按年份筛选。
fn render_year_bars_canvas(
    ui: &mut Ui<'_>,
    buckets: &[YearBucketView],
    selected_year: Option<i64>,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let max_count = buckets.iter().map(|b| b.count).max().unwrap_or(1).max(1);
    let label_color = ui.theme().muted_foreground;
    let pointer = ui.pointer();
    let resp = ui.canvas(Sizing::FILL, 36).track_pointer().paint(|p| {
        let (w, h) = p.size();
        if w <= 8.0 || buckets.is_empty() {
            return;
        }
        let hovered_idx = pointer.and_then(|(px, _)| {
            let rect = p.response().rect();
            (p.response().hovered() && rect.w > 0.0).then(|| {
                let rel = ((px - rect.x) / rect.w).clamp(0.0, 0.999);
                (rel * buckets.len() as f32) as usize
            })
        });
        let baseline_y = h - 13.0;
        p.line((0.0, baseline_y), (w, baseline_y), 1.0, palette.gridline);
        let step = w / buckets.len() as f32;
        let bar_w = (step * 0.65).clamp(6.0, 24.0);
        for (i, b) in buckets.iter().enumerate() {
            let is_hov = hovered_idx == Some(i);
            let ratio = b.count as f32 / max_count as f32;
            let bar_h = (ratio * (baseline_y - 3.0) + if is_hov { 2.0 } else { 0.0 }).clamp(3.0, baseline_y - 1.0);
            let x = i as f32 * step + (step - bar_w) * 0.5;
            let y = baseline_y - bar_h;
            let color = bar_color(selected_year == Some(b.year), is_hov, b.count == max_count, selected_year.is_some(), palette);
            p.rounded(Rect::new(x, y, bar_w, bar_h), [3.0, 3.0, 0.0, 0.0], color);
            if should_draw_year_label(i, buckets.len()) {
                let txt = format!("{:02}", b.year % 100);
                p.text(Font::ui(9.5), (x, baseline_y + 1.5), &txt, if is_hov { palette.accent_text } else { label_color });
            }
        }
    });
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    if resp.clicked()
        && let Some((px, _)) = pointer
        && !buckets.is_empty()
        && resp.rect().w > 0.0
    {
        let rel = ((px - resp.rect().x) / resp.rect().w).clamp(0.0, 0.999);
        let idx = (rel * buckets.len() as f32) as usize;
        if let Some(bucket) = buckets.get(idx) {
            actions.push(UiAction::ToggleYearFilter(bucket.year));
        }
    }
}

/// 计算单根柱子的填充色（对齐发布版 `--accent` / `--series-1-dim`）。
fn bar_color(selected: bool, hovered: bool, peak: bool, has_filter: bool, palette: &UiPalette) -> Color {
    if selected {
        palette.bar_fill
    } else if has_filter {
        palette.bar_dim
    } else if hovered {
        palette.bar_fill.alpha(0.82)
    } else if peak {
        palette.bar_fill
    } else {
        palette.bar_fill.alpha(0.75)
    }
}

/// 柱子数量较多时稀疏抽样显示年份尾标，避免横轴重叠。
fn should_draw_year_label(idx: usize, total: usize) -> bool {
    if total <= 12 {
        true
    } else {
        idx == 0 || idx + 1 == total || idx.is_multiple_of(2)
    }
}
