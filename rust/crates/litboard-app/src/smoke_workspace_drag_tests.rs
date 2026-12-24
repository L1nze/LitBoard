//! 在离屏帧验证真实拖动的预览、吸附方向和清除。

use super::*;
use cpui::Snapshot;
use litboard_ui::{TabDrop, ThemePreset, UiPalette, theme_for_preset};

const SOURCE: &str = "CPUI 与界面";
const FIRST: &str = "全部文献";

/// 四边和四角均显示与释放结果一致的半幅预览。
#[test]
fn tab_drag_preview_covers_edges_and_corners() {
    let cases = [
        ("01-left", (280.0, 425.0), TabDrop::Left),
        ("02-right", (893.0, 425.0), TabDrop::Right),
        ("03-top", (582.0, 82.0), TabDrop::Top),
        ("04-bottom", (582.0, 806.0), TabDrop::Bottom),
        ("05-top-left", (280.0, 123.0), TabDrop::Left),
        ("06-top-right", (851.0, 79.0), TabDrop::Top),
        ("07-bottom-right", (892.0, 758.0), TabDrop::Right),
        ("08-bottom-left", (318.0, 807.0), TabDrop::Bottom),
    ];
    for (name, pointer, edge) in cases {
        verify_drop(name, pointer, edge, ThemePreset::DEFAULT_LIGHT);
    }
    verify_drop("09-dark-right", (893.0, 425.0), TabDrop::Right, ThemePreset::ObsidianDark);
}

/// 检查预览可见、侧栏保持原样且松手成功。
fn verify_drop(name: &str, pointer: (f32, f32), edge: TabDrop, preset: ThemePreset) {
    let mut drag = DragFrames::new(true, preset);
    let before = border_score(drag.canvas.snapshot(), edge, preset);
    let sidebar = sidebar_pixels(drag.canvas.snapshot());
    drag.begin(SOURCE);
    drag.hold_at(pointer);
    let shown = border_score(drag.canvas.snapshot(), edge, preset);
    assert!(shown > before + 150, "{name}: before {before}, held {shown}");
    assert_eq!(sidebar, sidebar_pixels(drag.canvas.snapshot()), "{name}");
    assert_eq!(drag.app.state.view.workspace.visible_libraries().len(), 1);
    capture(&drag.canvas, &format!("{name}-held.png")).unwrap();
    drag.release();
    assert_eq!(drag.app.state.view.workspace.visible_libraries().len(), 2, "{name}");
    assert_tab_side(&drag.ctx, edge);
    assert!(border_score(drag.canvas.snapshot(), edge, preset) < shown / 2, "{name}");
    if name == "02-right" { capture(&drag.canvas, "10-released.png").unwrap(); }
}

/// 从标签位置核对实际分栏方向。
fn assert_tab_side(ctx: &Context, edge: TabDrop) {
    let (old_x, old_y) = tab_position(ctx, FIRST).unwrap();
    let (new_x, new_y) = tab_position(ctx, SOURCE).unwrap();
    let correct = match edge {
        TabDrop::Left => new_x < old_x && (new_y - old_y).abs() < 10.0,
        TabDrop::Right => new_x > old_x && (new_y - old_y).abs() < 10.0,
        TabDrop::Top => new_y < old_y && (new_x - old_x).abs() < 70.0,
        TabDrop::Bottom => new_y > old_y && (new_x - old_x).abs() < 70.0,
        TabDrop::Insert(_) => false,
    };
    assert!(correct, "{edge:?}: {:?} -> {:?}", (old_x, old_y), (new_x, new_y));
}

/// 离开或按 Esc 清除预览，单标签给出限制提示。
#[test]
fn tab_drag_preview_clears_on_exit_or_cancel() {
    let preset = ThemePreset::DEFAULT_LIGHT;
    let mut drag = DragFrames::new(true, preset);
    let baseline = border_score(drag.canvas.snapshot(), TabDrop::Left, preset);
    drag.begin(SOURCE);
    drag.hold_at((280.0, 425.0));
    assert!(border_score(drag.canvas.snapshot(), TabDrop::Left, preset) > baseline + 150);
    drag.hold_at((160.0, 425.0));
    assert_eq!(border_score(drag.canvas.snapshot(), TabDrop::Left, preset), baseline);
    capture(&drag.canvas, "11-outside-target.png").unwrap();
    drag.hold_at((280.0, 425.0));
    drag.ctx.input.push_key(Key::Escape);
    drag.draw();
    assert_eq!(border_score(drag.canvas.snapshot(), TabDrop::Left, preset), baseline);
    capture(&drag.canvas, "12-cancelled.png").unwrap();
    drag.release();
    assert_eq!(drag.app.state.view.workspace.visible_libraries().len(), 1);
    let mut single = DragFrames::new(false, preset);
    single.begin(FIRST);
    single.hold_at((280.0, 425.0));
    assert!(label_position(&single.ctx, "只有一个标签，无法分栏").is_ok());
    assert_eq!(border_score(single.canvas.snapshot(), TabDrop::Left, preset), baseline);
    capture(&single.canvas, "13-single-tab.png").unwrap();
    single.release();
    assert_eq!(single.app.state.view.workspace.all_tabs().len(), 1);
}

/// 计数目标边缘的主题色不透明描边像素。
fn border_score(image: &Snapshot, edge: TabDrop, preset: ThemePreset) -> usize {
    let (xs, ys) = match edge {
        TabDrop::Left => (274..285, 260..620),
        TabDrop::Right => (889..900, 260..620),
        TabDrop::Top => (406..745, 39..51),
        TabDrop::Bottom => (406..745, 802..814),
        TabDrop::Insert(_) => unreachable!(),
    };
    let color = UiPalette::for_preset(preset).accent_text;
    let byte = |value: f32| (value * 255.0).round() as u32;
    let pixel = 0xff000000 | byte(color.r) << 16 | byte(color.g) << 8 | byte(color.b);
    ys.flat_map(|y| xs.clone().map(move |x| (y * image.width as usize) + x))
        .filter(|&offset| image.pixels[offset] == pixel).count()
}

/// 采样两侧栏，确认预览不会盖住它们。
fn sidebar_pixels(image: &Snapshot) -> Vec<u32> {
    [110, 193, 1060, 1150].into_iter().flat_map(|x| [200, 350, 520, 710].map(move |y| image.pixels[y * image.width as usize + x])).collect()
}

/// 保存可重复输入拖动的离屏应用和画布。
struct DragFrames { app: LitBoardApp, ctx: Context, canvas: Offscreen }

impl DragFrames {
    /// 初始化指定主题的独立离屏窗口。
    fn new(two_tabs: bool, preset: ThemePreset) -> Self {
        litboard_ui::install_translations();
        let mut app = LitBoardApp::with_synthetic_count(12);
        app.state.dispatch(UiAction::SetThemePreset(preset));
        if two_tabs {
            app.state.dispatch(UiAction::Workspace(WorkspaceAction::OpenLocation(LibraryLocation::Folder("f_ui".into()))));
        }
        let mut drag = Self { app, ctx: Context::new(theme_for_preset(preset)), canvas: Offscreen::new(1280., 820., 1.).unwrap() };
        drag.draw();
        drag
    }

    /// 渲染两帧以完成 CPUI 布局和输入更新。
    fn draw(&mut self) {
        self.ctx.frame(&mut self.canvas, &mut self.app);
        self.ctx.frame(&mut self.canvas, &mut self.app);
    }

    /// 在标签文字位置按住鼠标。
    fn begin(&mut self, title: &str) {
        self.ctx.input.pointer = Some(tab_position(&self.ctx, title).unwrap());
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.draw();
    }

    /// 保持按住并将指针移到指定位置。
    fn hold_at(&mut self, pointer: (f32, f32)) {
        self.ctx.input.pointer = Some(pointer);
        self.draw();
    }

    /// 松手并绘制应用后的布局。
    fn release(&mut self) {
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.draw();
    }
}
