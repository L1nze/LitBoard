//! 处理引文画布的指针缩放、拖动和点选抑制。

use crate::graph_types::CitationGraphViewState;
use cpui::Response;

#[derive(Clone, Copy)]
struct CanvasDrag {
    start: (f32, f32),
    last: (f32, f32),
    moved: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct GraphGesture {
    drag: Option<CanvasDrag>,
}

impl GraphGesture {
    /// 应用当前帧的输入并报告是否发生拖动。
    pub(super) fn update(
        &mut self, graph: &mut CitationGraphViewState, response: Response,
        pointer: Option<(f32, f32)>, scroll: f32,
    ) -> bool {
        let rect = response.rect();
        if let Some(point) = pointer {
            if response.pressed() || response.released() && self.drag.is_some() {
                let drag = self.drag.get_or_insert(CanvasDrag { start: point, last: point, moved: false });
                drag.step(graph, point);
            } else if response.hovered() && scroll != 0.0 {
                zoom_at(graph, (rect.w, rect.h), (point.0 - rect.x, point.1 - rect.y), scroll);
            }
        }
        constrain_pan(graph, (rect.w, rect.h));
        let moved = self.drag.is_some_and(|drag| drag.moved);
        if !response.pressed() { self.drag = None; }
        moved
    }
}

impl CanvasDrag {
    /// 移动达到四像素后开始拖动画布。
    fn step(&mut self, graph: &mut CitationGraphViewState, point: (f32, f32)) {
        self.moved |= (point.0 - self.start.0).hypot(point.1 - self.start.1) >= 4.0;
        if !self.moved { return; }
        graph.pan_x += point.0 - self.last.0;
        graph.pan_y += point.1 - self.last.1;
        self.last = point;
    }
}

/// 返回节点投影和缩放所共用的中心。
pub(super) fn projection_center(w: f32, h: f32) -> (f32, f32) {
    (w * 0.5, projection_height(h) * 0.5 + 8.0)
}

/// 给图例预留画布底部空间。
pub(super) fn projection_height(height: f32) -> f32 {
    (height - 84.0).max(80.0)
}

/// 让滚轮前后的指针位置对应同一图中点。
fn zoom_at(graph: &mut CitationGraphViewState, size: (f32, f32), point: (f32, f32), scroll: f32) {
    let previous = graph.zoom;
    graph.set_zoom(previous * (-scroll * 0.0015).clamp(-1.0, 1.0).exp());
    let scale = graph.zoom / previous;
    let center = projection_center(size.0, size.1);
    graph.pan_x += (point.0 - center.0 - graph.pan_x) * (1.0 - scale);
    graph.pan_y += (point.1 - center.1 - graph.pan_y) * (1.0 - scale);
}

/// 让图的范围始终与画布内侧区域相交。
fn constrain_pan(graph: &mut CitationGraphViewState, (width, height): (f32, f32)) {
    let Some(first) = graph.nodes.first() else { return };
    let bounds = graph.nodes.iter().fold(
        ([first.norm_x, first.norm_x], [first.norm_y, first.norm_y]),
        |([left, right], [top, bottom]), node| (
            [left.min(node.norm_x), right.max(node.norm_x)],
            [top.min(node.norm_y), bottom.max(node.norm_y)],
        ),
    );
    graph.pan_x = constrain_axis(graph.pan_x, graph.zoom, width, bounds.0);
    graph.pan_y = constrain_axis(graph.pan_y, graph.zoom, projection_height(height), bounds.1);
}

/// 保留比例内边距并限制单轴平移。
fn constrain_axis(pan: f32, zoom: f32, span: f32, [low, high]: [f32; 2]) -> f32 {
    let low = span * (0.5 + (low - 0.5) * zoom);
    let high = span * (0.5 + (high - 0.5) * zoom);
    let margin = span * 0.15;
    pan.clamp(margin - high, span - margin - low)
}
