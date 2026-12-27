//! 以库中最新年份为锚点，绘制区间、早期汇总和全库筛选柱。
use crate::state::UiAction;
use crate::state_types::YearBucketView;
use crate::theme::UiPalette;
use cpui::{Color, CursorIcon, Font, Painter, Rect, Sizing, Ui};

pub(super) struct Chart {
    years: Vec<YearBucketView>,
    earlier: usize,
    pub(super) start: i64,
}

impl Chart {
    /// 补齐短区间的空年份，超长区间按实际年份展示。
    pub(super) fn new(buckets: &[YearBucketView], all: bool) -> Self {
        let Some(first) = buckets.first() else { return Self { years: vec![], earlier: 0, start: 0 }; };
        let last = buckets.last().unwrap().year;
        let start = last.saturating_sub(19);
        let first_year = if all { first.year } else { first.year.max(start) };
        let earlier = buckets.iter().take_while(|b| b.year < first_year).map(|b| b.count).sum();
        let years = if last.saturating_sub(first_year) > 50 {
            buckets.to_vec()
        } else {
            let mut source = buckets.iter().skip_while(|b| b.year < first_year).peekable();
            (first_year..=last).map(|year| {
                let count = source.next_if(|b| b.year == year).map_or(0, |b| b.count);
                YearBucketView { year, count }
            }).collect()
        };
        Self { years, earlier, start }
    }

    /// 仅计算当前显示年份的峰值。
    pub(super) fn peak(&self) -> Option<(i64, usize)> {
        self.years.iter().max_by_key(|b| (b.count, std::cmp::Reverse(b.year))).map(|b| (b.year, b.count))
    }

    /// 判断是否存在可以展开的早期数据。
    pub(super) fn expandable(&self) -> bool {
        self.earlier > 0 || self.years.first().is_some_and(|b| b.year < self.start)
    }

    /// 按展示区间响应悬停和实际柱点击。
    pub(super) fn render(&self, ui: &mut Ui<'_>, selected: Option<i64>, palette: &UiPalette, actions: &mut Vec<UiAction>, height: i32) {
        let pointer = ui.pointer();
        let count = self.years.len() + usize::from(self.earlier > 0);
        let response = ui.canvas(Sizing::FILL, height).track_pointer().paint(|p| {
            let hovered = pointer.filter(|_| p.response().hovered())
                .and_then(|(x, _)| bucket_index(x, p.response().rect(), count));
            self.draw(p, hovered, selected, palette);
        });
        if !response.hovered() && !response.clicked() { return; }
        let Some(index) = pointer.and_then(|(x, _)| bucket_index(x, response.rect(), count)) else { return; };
        if self.earlier > 0 && index == 0 {
            ui.tooltip(&response, format!("{} {} · {}", self.start, palette.t("年前", "and earlier"), self.earlier));
            return;
        }
        let bucket = &self.years[index - usize::from(self.earlier > 0)];
        ui.tooltip(&response, format!("{} · {}", bucket.year, bucket.count));
        ui.set_cursor(CursorIcon::Pointer);
        if response.clicked() { actions.push(UiAction::SelectChartYear(bucket.year)); }
    }

    /// 按同宽区间绘制年份与更早汇总。
    fn draw(&self, p: &mut Painter<'_>, hovered: Option<usize>, selected: Option<i64>, palette: &UiPalette) {
        let (width, height) = p.size();
        if width <= 8.0 || self.years.is_empty() { return; }
        let offset = usize::from(self.earlier > 0);
        let step = width / (self.years.len() + offset) as f32;
        let baseline = height - 13.0;
        let max = self.peak().unwrap().1.max(1);
        let stride = (21.0 / step).ceil().max(1.0) as usize;
        p.line((0.0, baseline), (width, baseline), 1.0, palette.gridline.alpha(0.60));
        if offset > 0 {
            let center = step / 2.0;
            draw_bar(p, center, step, baseline, 10.0, palette.bar_dim);
            p.text(Font::ui(9.5), ((center - 9.0).max(0.0), baseline + 1.5), palette.t("更早", "Old"), palette.text_secondary);
        }
        for (i, bucket) in self.years.iter().enumerate() {
            let center = (i as f32 + offset as f32 + 0.5) * step;
            let active = hovered == Some(i + offset);
            let color = bar_color(bucket, selected, active, palette);
            let height = if bucket.count == 0 { 2.0 } else { (bucket.count as f32 / max as f32 * (baseline - 2.0)).max(4.0) };
            draw_bar(p, center, step, baseline, height, color);
            if i.is_multiple_of(stride) {
                let text = format!("{:02}", bucket.year.rem_euclid(100));
                p.text(Font::ui(9.5), ((center - 5.5).clamp(0.0, (width - 11.0).max(0.0)), baseline + 1.5), &text,
                    if active || selected == Some(bucket.year) { palette.accent_text } else { palette.text_secondary });
            }
        }
    }
}

/// 将指针坐标映射到同宽年份桶。
fn bucket_index(x: f32, rect: Rect, count: usize) -> Option<usize> {
    (count > 0 && rect.w > 0.0).then(|| {
        let ratio = ((x - rect.x) / rect.w).clamp(0.0, 0.999);
        ((ratio * count as f32) as usize).min(count - 1)
    })
}

/// 绘制单个柱形。
fn draw_bar(p: &mut Painter<'_>, center: f32, step: f32, baseline: f32, height: f32, color: Color) {
    let width = (step * 0.55).min(20.0);
    p.rounded(Rect::new(center - width * 0.5, baseline - height, width, height), [2.0, 2.0, 0.0, 0.0], color);
}

/// 区分选中、悬停与空年份的柱色。
fn bar_color(bucket: &YearBucketView, selected: Option<i64>, hovered: bool, palette: &UiPalette) -> Color {
    if selected == Some(bucket.year) { palette.bar_fill }
    else if bucket.count == 0 { palette.gridline }
    else if hovered { palette.bar_dim.mix(palette.bar_fill, 0.5) }
    else if selected.is_some() { palette.bar_dim }
    else { palette.bar_dim.mix(palette.bar_fill, 0.25) }
}
