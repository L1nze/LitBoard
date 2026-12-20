//! 中间顶部可收起学术仪表盘统计卡片与交互式弹簧动效发表年份柱状图。
//! 参考 Linear / Zed 卡片微投影与悬停反馈，支持点击柱子按年份筛选与实时悬停年份提示。

use crate::state::{UiAction, UiViewState};
use crate::state_types::YearBucketView;
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, Font, IconName, Rect, Sizing, Ui};

/// 渲染统计面板（收起时折叠为单行摘要条，展开时呈四张学术卡片）。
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
    ui.row().w_fill().gap(8).items_stretch().children(|ui| {
        render_total_tile(ui, state, palette);
        render_pdf_tile(ui, state, palette);
        render_completeness_tile(ui, state, palette, actions);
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
        .rounded(9)
        .bg(palette.card_bg)
        .border(1, border)
        .shadow_sm()
        .children(|ui| {
            ui.icon(IconName::ChevronRight).size(13).text_color(palette.accent_text);
            ui.text(summary).text_sm().text_color(palette.text_secondary);
            ui.spacer();
            if ui.button("展开统计").ghost().small().clicked() {
                state.stats_collapsed = false;
            }
        });
}

/// 渲染卡片 1：文献总数与在读/未读占比。
fn render_total_tile(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    let strong = ui.theme().border_strong;
    ui.column()
        .w(108)
        .p(10)
        .gap(4)
        .rounded(10)
        .bg(palette.card_bg)
        .border(1, border)
        .shadow_sm()
        .hover(|s| s.border(1, strong))
        .children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text("文献总数").text_sm().muted();
                ui.spacer();
                ui.icon(IconName::Files).size(12).text_color(palette.accent_text);
            });
            ui.text(state.stats.total_active).text_size(22).font_bold().tabular_nums(true);
            ui.text(format_args!("在读 {} · 未读 {}", state.stats.reading_count, state.stats.unread_count))
                .text_sm()
                .text_color(palette.text_secondary);
        });
}

/// 渲染卡片 2：本地 PDF 覆盖率与附件计数。
fn render_pdf_tile(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let border = ui.theme().border;
    let strong = ui.theme().border_strong;
    ui.column()
        .w(112)
        .p(10)
        .gap(4)
        .rounded(10)
        .bg(palette.card_bg)
        .border(1, border)
        .shadow_sm()
        .hover(|s| s.border(1, strong))
        .children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text("本地 PDF").text_sm().muted();
                ui.spacer();
                ui.icon(IconName::FileText).size(12).text_color(palette.green_text);
            });
            ui.text(format_args!("{}%", state.stats.pdf_coverage_pct))
                .text_size(22)
                .font_bold()
                .text_color(palette.green_text)
                .tabular_nums(true);
            ui.text(format_args!("本地 {} / {} 篇", state.stats.local_pdf_count, state.stats.total_active))
                .text_sm()
                .text_color(palette.text_secondary);
        });
}

/// 渲染卡片 3：元数据五项完整度与缺 DOI / 缺摘要一键筛选链接。
fn render_completeness_tile(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let strong = ui.theme().border_strong;
    ui.column()
        .w(136)
        .p(10)
        .gap(4)
        .rounded(10)
        .bg(palette.card_bg)
        .border(1, border)
        .shadow_sm()
        .hover(|s| s.border(1, strong))
        .children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text("元数据完整度").text_sm().muted();
                ui.spacer();
                ui.icon(IconName::Sparkle).size(12).text_color(palette.accent_text);
            });
            ui.text(format_args!("{}%", state.stats.metadata_completeness_pct))
                .text_size(22)
                .font_bold()
                .text_color(palette.accent_text)
                .tabular_nums(true);
            ui.row().gap(6).items_center().children(|ui| {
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

/// 渲染卡片 4：发表年份分布交互柱状图卡片。
fn render_year_chart_tile(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let strong = ui.theme().border_strong;
    ui.column()
        .w_fill()
        .p(10)
        .gap(6)
        .rounded(10)
        .bg(palette.card_bg)
        .border(1, border)
        .shadow_sm()
        .hover(|s| s.border(1, strong))
        .children(|ui| {
            let buckets = visible_year_buckets(&state.stats.year_buckets, state.chart_all_years);
            render_chart_header(ui, state, palette);
            render_year_bars_canvas(ui, &buckets, state.selected_year, palette, actions);
        });
}

/// 渲染年份柱状图标题行（峰值徽标、全部/近十年切换与收起按钮）。
fn render_chart_header(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text("发表年份").text_sm().font_semibold().truncate();
        if let Some((yr, cnt)) = state.stats.peak_year {
            ui.row().px(6).py(1).rounded(999).bg(palette.accent_soft).children(|ui| {
                ui.text(format_args!("峰值 {yr}·{cnt}篇")).text_sm().text_color(palette.accent_text).truncate();
            });
        }
        ui.spacer();
        let toggle_lbl = if state.chart_all_years { "近十年" } else { "全部" };
        if ui.button(toggle_lbl).ghost().small().clicked() {
            state.chart_all_years = !state.chart_all_years;
        }
        if ui.button("收起统计").icon(IconName::ChevronUp).icon_only().ghost().small().tooltip("收起统计面板").clicked() {
            state.stats_collapsed = true;
        }
    });
}

/// 按全部年份或近十年截取柱状图年份桶。
fn visible_year_buckets(buckets: &[YearBucketView], all_years: bool) -> Vec<YearBucketView> {
    if all_years || buckets.len() <= 10 {
        return buckets.to_vec();
    }
    buckets[buckets.len() - 10..].to_vec()
}

/// 用 CPUI Canvas 绘制带悬停高亮与点击筛选动效的年份柱状图。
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
    let resp = ui.canvas(Sizing::FILL, 58).track_pointer().paint(|p| {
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
        let baseline_y = h - 15.0;
        p.line((0.0, baseline_y * 0.45), (w, baseline_y * 0.45), 1.0, palette.gridline);
        p.line((0.0, baseline_y), (w, baseline_y), 1.0, palette.gridline);
        let step = w / buckets.len() as f32;
        let bar_w = (step * 0.62).clamp(6.0, 26.0);
        for (i, b) in buckets.iter().enumerate() {
            let is_hov = hovered_idx == Some(i);
            let boost = if is_hov { 3.0 } else { 0.0 };
            let ratio = b.count as f32 / max_count as f32;
            let bar_h = (ratio * (baseline_y - 6.0) + boost).clamp(3.0, baseline_y - 2.0);
            let x = i as f32 * step + (step - bar_w) * 0.5;
            let y = baseline_y - bar_h;
            let color = bar_color(selected_year == Some(b.year), is_hov, b.count == max_count, selected_year.is_some(), palette);
            p.rounded(Rect::new(x, y, bar_w, bar_h), [3.5, 3.5, 1.0, 1.0], color);
            if should_draw_year_label(i, buckets.len()) {
                let txt = format!("{:02}", b.year % 100);
                p.text(Font::ui(10.0), (x, baseline_y + 2.0), &txt, if is_hov { palette.accent_text } else { label_color });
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

/// 计算单根柱子的填充色（区分选中、悬停高亮、峰值与常规柱）。
fn bar_color(selected: bool, hovered: bool, peak: bool, has_filter: bool, palette: &UiPalette) -> Color {
    if selected {
        palette.amber_text
    } else if hovered {
        palette.accent_text
    } else if has_filter {
        palette.bar_dim
    } else if peak {
        palette.bar_fill
    } else {
        palette.bar_fill.alpha(0.68)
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
