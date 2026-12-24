//! 用不接收指针的原位笔画标记目录放置区域。

use crate::{FolderDropMode, UiPalette};
use cpui::{Color, Id, MotionEffect, Painter, Path, Rect, Response, StrokeStyle, Ui};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(super) struct DropCue {
    anchor: Id,
    mode: FolderDropMode,
    rect: Rect,
    guide_x: f32,
}

/// 与目录行共用相同的层级缩进。
pub(super) fn folder_indent(depth: usize) -> f32 { 4.0 + depth as f32 * 14.0 }

impl DropCue {
    /// 将后插提示定位到展开分支末端。
    pub(super) fn row(response: &Response, mode: FolderDropMode, depth: usize, tail: Rect) -> Self {
        let row = response.rect();
        let guide_x = (row.x + folder_indent(depth) + 5.0).min(row.right() - 16.0);
        let rect = match mode {
            FolderDropMode::Before => insertion_span(row, guide_x, row.y - 1.0),
            FolderDropMode::After => insertion_span(row, guide_x, tail.bottom() + 1.0),
            _ => row.inset(1.0, 1.0),
        };
        Self { anchor: response.id(), mode, rect, guide_x }
    }

    /// 标记标题或树末尾的根级落点。
    pub(super) fn root(response: &Response, at_tail: bool) -> Self {
        let row = response.rect();
        let y = if at_tail { row.y + 3.0 } else { row.bottom() - 2.0 };
        let guide_x = row.x + folder_indent(0) + 5.0;
        Self { anchor: response.id(), mode: FolderDropMode::RootEnd, rect: insertion_span(row, guide_x, y), guide_x }
    }
}

/// 插入线以同级目录开头的位置为起点。
fn insertion_span(row: Rect, start: f32, y: f32) -> Rect {
    Rect::new(start, y, (row.right() - start - 6.0).max(0.0), 0.0)
}

/// 在滚动视口内绘制被动的绝对定位提示。
pub(super) fn paint_cue(ui: &mut Ui<'_>, origin: Rect, clip: Rect, cue: Option<DropCue>, palette: &UiPalette) {
    let elapsed = cue_elapsed(ui, cue.map(|cue| (cue.anchor, cue.mode)));
    let Some(cue) = cue else { return };
    if clip.w <= 0.0 || clip.h <= 0.0 { return; }
    let theme = ui.theme();
    let alpha = if theme.motion_enabled(MotionEffect::Reorder) && theme.motion_enabled(MotionEffect::Feedback) {
        let progress = (elapsed.as_secs_f32() / 0.15).min(1.0);
        if progress < 1.0 { ui.request_repaint_after(Duration::from_millis(16)); }
        1.0 - 0.65 * (1.0 - progress).powi(3)
    } else { 1.0 };
    ui.column().absolute().left(clip.x - origin.x).top(clip.y - origin.y).w(clip.w).h(clip.h)
        .overflow_hidden().children(|ui| {
            ui.canvas(clip.w, clip.h).pointer_events_none().paint(|p| {
                let rect = Rect::new(cue.rect.x - clip.x, cue.rect.y - clip.y, cue.rect.w, cue.rect.h);
                if cue.mode == FolderDropMode::Inside {
                    paint_nest(p, rect, cue.guide_x - clip.x, palette.accent_text, alpha);
                } else {
                    paint_line(p, rect, palette.accent_text, alpha);
                }
            });
        });
}

/// 同一行同一落区只启动一次短过渡。
fn cue_elapsed(ui: &mut Ui<'_>, target: Option<(Id, FolderDropMode)>) -> Duration {
    let now = ui.elapsed();
    ui.local_mut("folder-drop-cue", || (None, now), |previous| {
        if previous.0 != target { *previous = (target, now); }
        now.saturating_sub(previous.1)
    })
}

/// 绘制细线和明确的缩进端点。
fn paint_line(p: &mut Painter<'_>, rect: Rect, color: Color, alpha: f32) {
    if rect.w <= 0.0 { return; }
    let end = rect.right() - rect.w.min(28.0) * (1.0 - alpha);
    let color = color.alpha(alpha);
    p.line((rect.x, rect.y), (end, rect.y), 2.0, color);
    p.rounded(Rect::new(rect.x - 2.5, rect.y - 2.5, 5.0, 5.0), 2.5, color);
}

/// 用浅色圆角描边和折线提示嵌套。
fn paint_nest(p: &mut Painter<'_>, rect: Rect, guide: f32, color: Color, alpha: f32) {
    p.rounded(rect, 6.0, color.alpha(alpha * 0.12));
    let mut outline = Path::new();
    outline.rounded_rect(rect, 6.0);
    p.stroke_path(&outline, StrokeStyle::new(1.0), color.alpha(alpha * 0.48));
    let y = rect.bottom() - 4.0;
    let x = guide.min(rect.right() - 14.0);
    let end = x + 9.0 - 6.0 * (1.0 - alpha);
    let marker = color.alpha(alpha * 0.85);
    p.line((x, y - 6.0), (x, y), 1.25, marker);
    p.line((x, y), (end, y), 1.25, marker);
    p.line((end - 2.5, y - 2.5), (end, y), 1.25, marker);
}
