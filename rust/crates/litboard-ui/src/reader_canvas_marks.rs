//! PDF 画布按页面方向投影笔迹、截图与可点击区域。

use super::geometry::PageProjection;
use crate::reader_types::{ReaderAnnotOverlay, ReaderPdfPage, ReaderTabView};
use cpui::{Color, Painter, Path, StrokeStyle, Ui};

/// 读取当前位图的原始边界及页面自带旋转。
pub(super) fn projection(tab: &ReaderTabView, page: usize, width: f32, height: f32) -> PageProjection {
    let bounds = tab.page_bounds_list.get(page).copied().unwrap_or(tab.page_bounds);
    let (bounds, native) = tab.pdf_pages.get(&page).map_or((bounds, 0), |data| (data.bounds, data.rotation));
    PageProjection { bounds, width, height, rotation: (tab.rotation_deg + native) % 360 }
}

/// 根据真实 PDF 坐标匹配链接区域。
pub(super) fn hit(tab: &ReaderTabView, page: usize, norm: [f32; 2]) -> Option<usize> {
    let data = tab.pdf_pages.get(&page)?;
    let [x, y] = super::geometry::unrotate_normalized(norm, (tab.rotation_deg + data.rotation) % 360);
    let [left, bottom, right, top] = data.bounds;
    let x = left + f64::from(x) * (right - left);
    let y = top - f64::from(y) * (top - bottom);
    data.links.iter().position(|link| {
        let [x0, y0, x1, y1] = link.rect;
        x0 <= x && x <= x1 && y0 <= y && y <= y1
    })
}

/// 绘制对应批注的受管截图。
pub(super) fn paint_images(ui: &mut Ui<'_>, data: Option<&ReaderPdfPage>, overlays: &[ReaderAnnotOverlay], projection: &PageProjection) {
    let Some(data) = data else { return };
    for ann in overlays {
        let Some(source) = &ann.image else { continue };
        let Some((_, image)) = data.images.iter().find(|(key, _)| key == source) else { continue };
        let Some(px) = ann.rects.first().and_then(|&r| projection.rect(r)) else { continue };
        ui.column().absolute().left(px.x).top(px.y).w(px.w).h(px.h).children(|ui| {
            ui.image(image).size(px.w, px.h);
        });
    }
}

/// 逐点描绘手写笔迹，保留单点。
fn paint_ink(p: &mut Painter<'_>, ann: &ReaderAnnotOverlay, projection: &PageProjection, color: Color) {
    let mut path = Path::new();
    let mut first = true;
    let width = (projection.width / (projection.bounds[2] - projection.bounds[0]) as f32).clamp(0.6, 6.0) * 1.5;
    for &point in ann.points.iter() {
        if !point.iter().all(|v| v.is_finite()) { first = true; continue; }
        let [x, y] = projection.point(point);
        if first { path.move_to(x, y); } else { path.line_to(x, y); }
        first = false;
    }
    if ann.points.len() == 1 && !first {
        let [x, y] = projection.point(ann.points[0]);
        p.rounded(cpui::Rect::new(x - width / 2., y - width / 2., width, width), width / 2., color);
    } else { p.stroke_path(&path, StrokeStyle::new(width), color); }
}

/// 绘制当前页批注标记。
pub(super) fn paint_annotations(p: &mut Painter<'_>, overlays: &[ReaderAnnotOverlay], projection: &PageProjection) {
    for ann in overlays {
        let base = Color::hex(ann.color_hex);
        if ann.kind == "ink" && !ann.points.is_empty() {
            paint_ink(p, ann, projection, base);
            continue;
        }
        for &r in &ann.rects {
            let Some(px) = projection.rect(r) else { continue };
            match ann.kind.as_str() {
                "underline" => p.rect(projection.underline(px), base.alpha(0.90)),
                "note" => {
                    p.rounded(px, 2.0, base.alpha(0.20));
                    p.rect(cpui::Rect::new(px.x, px.y, 3.0, px.h), base.alpha(0.92));
                }
                "snapshot" | "image" | "ink" => super::stroke_rect_box(p, px, 1.5, base),
                _ => p.rounded(px, 2.0, base.alpha(0.32)),
            }
        }
    }
}
