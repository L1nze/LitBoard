//! PDF 旋转画布与文档坐标之间的双向变换。

use cpui::Rect;

/// 屏幕归一化坐标映射到未旋转页面。
pub(super) fn unrotate_normalized([x, y]: [f32; 2], rotation: u16) -> [f32; 2] {
    match rotation % 360 {
        90 => [y, 1.0 - x],
        180 => [1.0 - x, 1.0 - y],
        270 => [1.0 - y, x],
        _ => [x, y],
    }
}

/// 将原始页面归一化坐标转换至旋转后的画布。
fn rotate_normalized([x, y]: [f32; 2], rotation: u16) -> [f32; 2] {
    unrotate_normalized([x, y], (360 - rotation % 360) % 360)
}

/// 页面坐标变换参数，统一绘制批注、选区和搜索命中。
pub(super) struct PageProjection {
    pub(super) bounds: [f64; 4],
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) rotation: u16,
}

impl PageProjection {
    /// 将 PDF 原始点投影至旋转画布。
    pub(super) fn point(&self, [x, y]: [f64; 2]) -> [f32; 2] {
        let [left, bottom, right, top] = self.bounds;
        let norm = [((x - left) / (right - left).max(1.)) as f32, ((top - y) / (top - bottom).max(1.)) as f32];
        let [x, y] = rotate_normalized(norm, self.rotation);
        [x * self.width, y * self.height]
    }

    /// PDF 左下坐标转为旋转后的画布矩形。
    pub(super) fn rect(&self, r: [f64; 4]) -> Option<Rect> {
        if !r.iter().all(|n| n.is_finite()) { return None; }
        let a = self.point([r[0], r[3]]);
        let z = self.point([r[2], r[1]]);
        let (x0, y0) = (a[0].min(z[0]), a[1].min(z[1]));
        let (x1, y1) = (a[0].max(z[0]), a[1].max(z[1]));
        if x1 < 0.0 || y1 < 0.0 || x0 > self.width || y0 > self.height { return None; }
        let (w, h) = ((x1 - x0).max(2.0), (y1 - y0).max(2.0));
        Some(Rect::new(x0, y0, w, h))
    }

    /// 下划线标记随页面旋转，仍位于原文字的下边缘。
    pub(super) fn underline(&self, px: Rect) -> Rect {
        match self.rotation % 360 {
            90 => Rect::new(px.x, px.y, 2.2, px.h),
            180 => Rect::new(px.x, px.y, px.w, 2.2),
            270 => Rect::new(px.x + px.w - 1.5, px.y, 2.2, px.h),
            _ => Rect::new(px.x, px.y + px.h - 1.5, px.w, 2.2),
        }
    }
}

/// 验证各直角旋转下选区逆变换及标记位置一致。
#[test]
fn rotated_selection_and_overlay_match_page() {
    let bounds = [0.0, 0.0, 400.0, 200.0];
    let r = [40.0, 140.0, 120.0, 180.0];
    for rotation in [0, 90, 180, 270] {
        let screen = rotate_normalized([0.2, 0.2], rotation);
        let restored = unrotate_normalized(screen, rotation);
        assert!((restored[0] - 0.2).abs() < 0.001 && (restored[1] - 0.2).abs() < 0.001);
        let projection = PageProjection { bounds, rotation, width: 400.0, height: 400.0 };
        let rect = projection.rect(r).unwrap();
        assert!((rect.x + rect.w * 0.5 - screen[0] * 400.0).abs() < 0.01);
        assert!((rect.y + rect.h * 0.5 - screen[1] * 400.0).abs() < 0.01);
    }
}
