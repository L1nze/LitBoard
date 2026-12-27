//! 离屏验证引文画布的缩放锚点、拖动、点选与复位。
#![forbid(unsafe_code)]

use cpui::accesskit::Rect;
use cpui::{Context, CursorIcon, Offscreen, TextScale};
use litboard_app::LitBoardApp;
use litboard_ui::{GraphNodeView, UiLanguage, install_translations, litboard_light_theme};

struct GraphDesk {
    app: LitBoardApp,
    ctx: Context,
    target: Offscreen,
}

impl GraphDesk {
    /// 打开含两个已知坐标节点的隔离工作区。
    fn open(size: (f32, f32), language: UiLanguage, font_scale: u16) -> Self {
        install_translations();
        let mut app = LitBoardApp::with_synthetic_count(0);
        let view = &mut app.state.view;
        view.graph_view.open = true;
        view.graph_view.nodes = vec![node("first", 0.36, 0.41), node("second", 0.68, 0.51)];
        view.language = language;
        view.settings.language_id = language.tag().into();
        view.settings.font_scale_pct = font_scale;
        let mut ctx = Context::new(litboard_light_theme());
        ctx.set_text_scale(TextScale::Fixed(litboard_ui::settings_state::effective_text_scale(font_scale)));
        let target = Offscreen::new(size.0, size.1, 1.0).unwrap();
        let mut desk = Self { app, ctx, target };
        desk.frame();
        desk.frame();
        desk
    }

    /// 推进一帧实际鼠标事件。
    fn frame(&mut self) -> CursorIcon {
        self.ctx.frame(&mut self.target, &mut self.app).cursor
    }

    /// 从无障碍树查找双语控件位置。
    fn bounds(&self, text: &str) -> Rect {
        self.ctx.accessibility().nodes.iter().map(|(_, n)| n)
            .filter(|node| node.label() == Some(text) || node.value() == Some(text))
            .find_map(|node| node.bounds()).unwrap_or_else(|| panic!("missing {text}"))
    }

    /// 复算指定节点在当前图面的位置。
    fn point(&self, bounds: Rect, index: usize) -> (f32, f32) {
        let graph = &self.app.state.view.graph_view;
        let node = &graph.nodes[index];
        let usable_height = (bounds.height() as f32 - 84.0).max(80.0);
        (
            bounds.x0 as f32 + bounds.width() as f32 * (0.5 + (node.norm_x - 0.5) * graph.zoom) + graph.pan_x,
            bounds.y0 as f32 + 8.0 + usable_height * (0.5 + (node.norm_y - 0.5) * graph.zoom) + graph.pan_y,
        )
    }

    /// 在指定坐标按住主鼠标键。
    fn press(&mut self, point: (f32, f32)) {
        self.ctx.input.pointer = Some(point);
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.frame();
        self.ctx.input.pressed = false;
    }

    /// 移动当前指针，保留主鼠标键状态。
    fn move_pointer(&mut self, point: (f32, f32)) -> CursorIcon {
        self.ctx.input.pointer = Some(point);
        self.frame()
    }

    /// 在指定位置释放鼠标键。
    fn release(&mut self, point: (f32, f32)) {
        self.ctx.input.pointer = Some(point);
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.frame();
        self.ctx.input.released = false;
    }

    /// 向当前指针位置送出一帧滚轮输入。
    fn wheel(&mut self, point: (f32, f32), delta: f32) {
        self.ctx.input.pointer = Some(point);
        self.ctx.input.scroll = delta;
        self.frame();
        self.ctx.input.scroll = 0.0;
    }
}

/// 生成布局已知的独立节点。
fn node(id: &str, norm_x: f32, norm_y: f32) -> GraphNodeView {
    GraphNodeView {
        id: id.into(), title: id.into(), short_label: id.into(), authors: "Author".into(),
        year: Some(2025), venue: "Sample".into(), abstract_text: String::new(), cited_by: 0,
        in_deg: 0, out_deg: 0, page_rank: 0.0, bridge_score: 0.0, community: 0,
        seed: false, is_bridge: false, norm_x, norm_y, radius: 9.0, show_label: true,
    }
}

/// 检查窄窗图面、滚轮锚点及缩放上下限。
#[test]
fn wheel_keeps_node_under_pointer_and_clamps_zoom() {
    let mut desk = GraphDesk::open((1120.0, 640.0), UiLanguage::EnUs, 125);
    let bounds = desk.bounds("Citation canvas");
    let hint = desk.bounds("Scroll to zoom · Drag to pan");
    let reset = desk.bounds("Reset view");
    let export = desk.bounds("Export HTML");
    let back = desk.bounds("Back to library");
    assert_eq!(desk.ctx.text_scale(), TextScale::Fixed(1.5));
    assert!(bounds.width() > 400.0 && bounds.height() > 400.0);
    assert!(hint.y0 >= bounds.y1 && hint.x1 < bounds.x1);
    assert!(reset.x1 <= export.x0 && export.x1 <= back.x0 && back.x1 < 1120.0 && back.y1 < bounds.y0);
    let point = desk.point(bounds, 1);
    desk.wheel(point, -120.0);
    let projected = desk.point(bounds, 1);
    assert!(desk.app.state.view.graph_view.zoom > 1.0);
    assert!((point.0 - projected.0).hypot(point.1 - projected.1) < 0.01);
    for _ in 0..10 { desk.wheel(point, -600.0); }
    assert_eq!(desk.app.state.view.graph_view.zoom, 2.4);
    for _ in 0..10 { desk.wheel(point, 600.0); }
    assert_eq!(desk.app.state.view.graph_view.zoom, 0.55);
    let projected = desk.point(bounds, 1);
    assert!((point.0 - projected.0).hypot(point.1 - projected.1) < 0.01);
    desk.wheel((bounds.x0 as f32 - 25.0, point.1), -120.0);
    assert_eq!(desk.app.state.view.graph_view.zoom, 0.55);
}

/// 区分点选、拖动松手与新的点选。
#[test]
fn releasing_drag_over_node_preserves_selection_until_next_click() {
    let mut desk = GraphDesk::open((1600.0, 900.0), UiLanguage::ZhCn, 100);
    let bounds = desk.bounds("引文画布");
    let first = desk.point(bounds, 0);
    let blank = (bounds.x0 as f32 + 20.0, bounds.y0 as f32 + 20.0);
    assert_eq!(desk.move_pointer(blank), CursorIcon::Grab);
    assert_eq!(desk.move_pointer(first), CursorIcon::Pointer);
    desk.press(first);
    desk.release(first);
    assert_eq!(desk.app.state.view.graph_view.selected_node_id.as_deref(), Some("first"));
    let second = desk.point(bounds, 1);
    let end = (second.0 + 56.0, second.1 - 38.0);
    desk.press(second);
    assert_eq!(desk.move_pointer(end), CursorIcon::Grabbing);
    desk.release(end);
    let graph = &desk.app.state.view.graph_view;
    assert_eq!(graph.selected_node_id.as_deref(), Some("first"));
    assert!((graph.pan_x - 56.0).abs() < 0.01 && (graph.pan_y + 38.0).abs() < 0.01);
    desk.press(end);
    desk.release(end);
    assert_eq!(desk.app.state.view.graph_view.selected_node_id.as_deref(), Some("second"));
}

/// 交替滚轮和按钮缩放后拖动没有边界跳变。
#[test]
fn viewport_constraints_follow_wheel_toolbar_and_drag() {
    let mut desk = GraphDesk::open((1120.0, 640.0), UiLanguage::EnUs, 125);
    let bounds = desk.bounds("Citation canvas");
    let (left, right, y) = (bounds.x0 as f32 + 3.0, bounds.x1 as f32 - 3.0, bounds.y0 as f32 + 36.0);
    for _ in 0..8 {
        desk.wheel((left, y), -400.0);
        desk.wheel((right, y), 400.0);
    }
    let zoom_before = desk.app.state.view.graph_view.zoom;
    let plus = desk.bounds("+");
    let center = (((plus.x0 + plus.x1) * 0.5) as f32, ((plus.y0 + plus.y1) * 0.5) as f32);
    desk.press(center);
    desk.release(center);
    assert!(desk.app.state.view.graph_view.zoom > zoom_before);
    let pan_before = desk.app.state.view.graph_view.pan_x;
    desk.press((right, y));
    desk.move_pointer((right + 1.0, y));
    assert_eq!(desk.app.state.view.graph_view.pan_x, pan_before);
    desk.move_pointer((right + 1000.0, y));
    desk.release((right + 1000.0, y));
    let leftmost = desk.point(bounds, 0).0;
    assert!(leftmost <= (bounds.x0 + bounds.width() * 0.85) as f32 + 0.02, "pan lost the visible graph");
}

/// 验证移出后松手清理拖动并可恢复视口。
#[test]
fn outside_release_ends_drag_and_reset_preserves_selection() {
    let mut desk = GraphDesk::open((1120.0, 640.0), UiLanguage::EnUs, 125);
    let bounds = desk.bounds("Citation canvas");
    let point = desk.point(bounds, 0);
    desk.press(point);
    desk.release(point);
    desk.wheel(point, -130.0);
    desk.press(point);
    let outside = (bounds.x1 as f32 + 20.0, point.1);
    desk.move_pointer(outside);
    desk.release(outside);
    let pan = desk.app.state.view.graph_view.pan_x;
    assert!(pan > 0.0);
    desk.move_pointer(point);
    assert_eq!(desk.app.state.view.graph_view.pan_x, pan);
    let reset = desk.bounds("Reset view");
    let center = (((reset.x0 + reset.x1) * 0.5) as f32, ((reset.y0 + reset.y1) * 0.5) as f32);
    desk.press(center);
    desk.release(center);
    let graph = &desk.app.state.view.graph_view;
    assert_eq!((graph.zoom, graph.pan_x, graph.pan_y), (1.0, 0.0, 0.0));
    assert_eq!(graph.selected_node_id.as_deref(), Some("first"));
}
