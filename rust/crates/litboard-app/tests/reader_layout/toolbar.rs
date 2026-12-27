//! 用真实 PDF 和离屏键鼠验证缩放、显示菜单、窄栏及批注色点。

use super::*;
use cpui::{CursorIcon, Key, accesskit::Rect};
use litboard_ui::{TabDrop, reader_types::ReaderToolMode};

struct Desk {
    app: LitBoardApp,
    ctx: Context,
    target: Offscreen,
    _dir: tempfile::TempDir,
}

impl Desk {
    /// 使用隔离 PDF 和持久化语言、字号启动。
    fn open(w: f32, h: f32, font: u16, english: bool) -> Self {
        install_translations();
        let dir = tempfile::tempdir().unwrap();
        let cfg = AppSettings { font_scale_pct: font, language: if english { "en-US" } else { "zh-CN" }.into(), ..Default::default() };
        save_settings_atomic(dir.path(), &cfg).unwrap();
        let mut app = reader(dir.path());
        app.state.view.left_sidebar_collapsed = false;
        app.state.view.right_sidebar_collapsed = false;
        let mut desk = Self { app, ctx: Context::new(litboard_light_theme()), target: Offscreen::new(w, h, 1.0).unwrap(), _dir: dir };
        desk.render();
        desk
    }

    /// 推进当前界面并完成几何收敛。
    fn render(&mut self) {
        for _ in 0..4 {
            let t = self.ctx.input.time.unwrap_or_else(std::time::Instant::now);
            self.ctx.input.time = Some(t + std::time::Duration::from_millis(80));
            self.ctx.frame(&mut self.target, &mut self.app);
        }
    }

    /// 查找命名控件并返回实际点击范围。
    fn bounds(&self, label: &str) -> Rect {
        self.ctx.accessibility().nodes.iter().filter(|(_, n)| n.label() == Some(label) || n.value() == Some(label))
            .filter_map(|(_, n)| n.bounds()).min_by(|a, b| a.x0.total_cmp(&b.x0))
            .unwrap_or_else(|| panic!("missing {label}"))
    }

    /// 单击控件并推进菜单或页面变更。
    fn click(&mut self, label: &str) {
        let rect = self.bounds(label);
        click(&mut self.app, &mut self.ctx, &mut self.target, rect);
        self.render();
    }

    /// 模拟非文本键触发当前焦点。
    fn key(&mut self, key: Key) {
        self.ctx.input.push_key(key);
        self.render();
    }
}

/// 双侧栏展开时常用 PDF 工具占一行。
#[test]
fn reader_toolbar_fits_chinese_and_large_english() {
    for (width, height, font, english) in [(1280.0, 820.0, 100, false), (1600.0, 900.0, 125, true)] {
        let desk = Desk::open(width, height, font, english);
        let labels = if english { ["Previous", "Fit width", "Select text", "Find in document", "OCR", "View options", "Return to library"] }
            else { ["上页", "适合宽度", "划词选字", "文内检索", "OCR", "显示选项", "返回库"] };
        assert_toolbar_rows(&desk, labels, 34.0);
        capture(&desk.target, if english { "reader-toolbar-en-125" } else { "reader-toolbar-zh-100" });
    }
}

/// 窄分栏的 OCR 进度和取消仍在工具区内。
#[test]
fn reader_toolbar_wraps_with_visible_ocr_controls() {
    let mut desk = Desk::open(1600.0, 900.0, 125, true);
    let tab = desk.app.state.view.workspace.active().cloned().unwrap();
    desk.app.state.dispatch(UiAction::Workspace(WorkspaceAction::Move { tab, pane: 0, drop: TabDrop::Right }));
    desk.app.state.view.reader_tabs[0].ocr_running = true;
    desk.app.state.view.reader_tabs[0].ocr_progress_pct = 42;
    desk.render();
    assert_toolbar_rows(&desk, ["Previous", "Fit width", "Select text", "Find in document", "Cancel OCR", "View options", "OCR 42%"], 60.0);
    capture(&desk.target, "reader-toolbar-split-ocr");
    desk.click("Cancel OCR");
    assert!(!desk.app.state.view.reader_tabs[0].ocr_running);
}

/// 按实际控件范围核对工具栏的横竖边界。
fn assert_toolbar_rows(desk: &Desk, labels: [&str; 7], height: f64) {
    let upper = desk.bounds(labels[0]).y0;
    for label in labels {
        let rect = desk.bounds(label);
        assert!(rect.x0 >= 40.0 && rect.x1 <= f64::from(desk.target.snapshot().width) - 40.0
            && rect.width() >= 10.0 && rect.height() > 0.0 && rect.y1 - upper <= height, "{label} clipped or wrapped too far: {rect:?}, baseline {upper}");
    }
}

/// 验证实际菜单切换版式并保留划词快捷工具。
#[test]
fn reader_toolbar_menu_and_fit_use_existing_actions() {
    let mut desk = Desk::open(1280.0, 820.0, 100, false);
    desk.click("放大");
    let zoomed = desk.app.state.view.reader_tabs[0].zoom_pct;
    desk.click("适合宽度");
    assert!(desk.app.state.view.reader_tabs[0].zoom_pct < zoomed);
    desk.click("框选识公式");
    assert_eq!(desk.app.state.view.reader_tabs[0].tool_mode, ReaderToolMode::FormulaCrop);
    desk.click("显示选项");
    assert!(desk.bounds("外部打开").height() > 0.0);
    desk.key(Key::Escape);
    assert!(!desk.ctx.accessibility().nodes.iter().any(|(_, n)| n.label() == Some("外部打开")));
    desk.click("显示选项");
    desk.click("纯文本");
    assert!(!desk.app.state.view.reader_tabs[0].bitmap_mode);
    desk.click("图文");
    assert!(desk.app.state.view.reader_tabs[0].bitmap_mode);
}

/// 用鼠标与键盘在真实划词浮层选择颜色。
#[test]
fn reader_toolbar_popover_swatches_support_keyboard_and_pointer() {
    let mut desk = Desk::open(1280.0, 820.0, 100, false);
    let tab = &mut desk.app.state.view.reader_tabs[0];
    tab.popover.open = true;
    tab.popover.anchor_vp = [170.0, 235.0];
    tab.excerpt_text = "随着加载频率增加，结构响应逐渐降低。".into();
    desk.render();
    let blue = desk.bounds("蓝色高亮");
    desk.ctx.input.pointer = Some((((blue.x0 + blue.x1) / 2.0) as f32, ((blue.y0 + blue.y1) / 2.0) as f32));
    assert_eq!(desk.ctx.frame(&mut desk.target, &mut desk.app).cursor, CursorIcon::Pointer);
    desk.click("蓝色高亮");
    assert_eq!(desk.app.state.view.reader_tabs[0].annot_color_hex, 0x60a5fa);
    desk.key(Key::Tab);
    desk.key(Key::Space);
    assert_eq!(desk.app.state.view.reader_tabs[0].annot_color_hex, 0xf472b6);
    assert!(desk.ctx.accessibility().nodes.iter().any(|(_, n)| n.label() == Some("粉色高亮") && n.description() == Some("已选中")));
    capture(&desk.target, "reader-popover-swatches");
}
