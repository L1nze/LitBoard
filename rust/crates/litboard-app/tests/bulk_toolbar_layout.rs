//! 用合成文献验证批量工具栏换行和点击范围。
#![forbid(unsafe_code)]

use cpui::accesskit::{Node, Rect, Role};
use cpui::{Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_ui::{ExportTarget, GovAction, TabDrop, UiAction, UiLanguage, WorkspaceAction, install_translations, litboard_light_theme};
use std::time::{Duration, Instant};

struct Desktop {
    app: LitBoardApp,
    ctx: Context,
    target: Offscreen,
    size: (f32, f32),
}

impl Desktop {
    /// 展开双侧栏并勾选一篇合成文献。
    fn open(width: f32, height: f32, language: UiLanguage, scale: u16) -> Self {
        install_translations();
        let mut app = LitBoardApp::with_synthetic_count(3);
        let view = &mut app.state.view;
        view.language = language;
        view.settings.language_id = language.tag().into();
        view.settings.font_scale_pct = scale;
        view.left_sidebar_collapsed = false;
        view.right_sidebar_collapsed = false;
        app.state.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(
            app.state.view.visible_papers[0].id.clone(),
        )));
        let ctx = Context::new(litboard_light_theme());
        let target = Offscreen::new(width, height, 1.0).unwrap();
        let mut desk = Self { app, ctx, target, size: (width, height) };
        desk.render();
        desk
    }

    /// 推进布局、焦点和过渡动画。
    fn render(&mut self) {
        let start = self.ctx.input.time.unwrap_or_else(Instant::now);
        for pass in 1..=3 {
            self.ctx.input.time = Some(start + Duration::from_millis(pass * 400));
            self.ctx.frame(&mut self.target, &mut self.app);
        }
    }

    /// 查找文本或控件对应的实际边界。
    fn bounds(&self, text: &str) -> Rect {
        self.ctx.accessibility().nodes.iter().map(|(_, n)| n)
            .filter(|n| n.label() == Some(text) || n.value() == Some(text))
            .find_map(Node::bounds).unwrap_or_else(|| panic!("missing {text}"))
    }

    /// 根据计数位置识别同一窗格的文献表。
    fn table_for(&self, count: Rect) -> Rect {
        self.ctx.accessibility().nodes.iter().map(|(_, node)| node)
            .filter(|node| node.role() == Role::Table)
            .filter_map(Node::bounds).find(|table| table.x0 <= count.x0 && table.x1 >= count.x1)
            .expect("checked library table")
    }

    /// 查找文献表上方的指定按钮。
    fn toolbar_control(&self, text: &str, count: Rect, table: Rect) -> Rect {
        let rect = self.ctx.accessibility().nodes.iter().map(|(_, n)| n)
            .filter(|node| node.label() == Some(text))
            .filter_map(Node::bounds)
            .find(|rect| rect.x0 >= table.x0 - 1.0 && rect.x0 < table.x1
                && rect.y0 >= count.y0 - 20.0 && rect.y1 <= table.y0 + 1.0)
            .unwrap_or_else(|| panic!("missing toolbar {text} at {:?}, count={count:?}, table={table:?}", self.size));
        assert!(rect.width() > 0.0 && rect.x1 <= table.x1 + 1.0, "{text} at {rect:?} overflows {table:?}");
        rect
    }

    /// 确认菜单项目完全在窗口内。
    fn menu_item(&self, text: &str) -> Rect {
        let rect = self.ctx.accessibility().nodes.iter().map(|(_, node)| node)
            .filter(|node| node.role() == Role::MenuItem && node.label() == Some(text))
            .find_map(Node::bounds).unwrap_or_else(|| panic!("missing menu item {text}"));
        assert_inside(rect, self.size);
        rect
    }

    /// 在实际屏幕坐标点击并等待界面稳定。
    fn click(&mut self, rect: Rect) {
        assert_inside(rect, self.size);
        self.ctx.input.pointer = Some((((rect.x0 + rect.x1) / 2.0) as f32, ((rect.y0 + rect.y1) / 2.0) as f32));
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.pressed = false;
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.released = false;
        self.render();
    }

    /// 在已勾选的库标签旁打开一个空选区。
    fn split_library(&mut self) {
        let first = self.app.state.view.workspace.active().unwrap().clone();
        self.app.state.dispatch(UiAction::Workspace(WorkspaceAction::NewLibrary));
        let second = self.app.state.view.workspace.active().unwrap().clone();
        self.app.state.dispatch(UiAction::Workspace(WorkspaceAction::Move {
            tab: second, pane: 0, drop: TabDrop::Right,
        }));
        self.app.state.dispatch(UiAction::Workspace(WorkspaceAction::Select(first)));
        self.render();
        assert_eq!(self.app.state.view.workspace.visible_libraries().len(), 2);
    }

    /// 在指定目录保存本次离屏渲染。
    fn capture(&self, name: &str) {
        let Some(dir) = std::env::var_os("LITBOARD_BULK_TOOLBAR_SHOTS") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let snap = self.target.snapshot();
        let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(file, snap.width, snap.height);
        encoder.set_color(png::ColorType::Rgba);
        let rgba: Vec<_> = snap.pixels.iter()
            .flat_map(|p| [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]).collect();
        encoder.write_header().unwrap().write_image_data(&rgba).unwrap();
    }
}

/// 核对非空控件完整留在窗口内。
fn assert_inside(rect: Rect, (width, height): (f32, f32)) {
    assert!(rect.x0 >= 0.0 && rect.y0 >= 0.0 && rect.x1 <= f64::from(width) && rect.y1 <= f64::from(height)
        && rect.width() > 0.0 && rect.height() > 0.0, "{rect:?} outside {width}×{height}");
}

/// 核对双语选中数量的单行显示。
fn horizontal_count(desk: &Desktop, language: UiLanguage, scale: u16) -> Rect {
    let text = if language == UiLanguage::ZhCn { "已选 1 篇" } else { "1 selected" };
    let count = desk.bounds(text);
    let scale = f64::from(scale) / 100.0;
    assert!(count.height() <= 30.0 * scale && count.width() >= 48.0 * scale, "{text} 换行或截断：{count:?}");
    count
}

/// 中英文的常用批量操作仍可直接点击。
fn check_toolbar(desk: &Desktop, language: UiLanguage, scale: u16, narrow: bool) {
    let count = horizontal_count(desk, language, scale);
    let table = desk.table_for(count);
    let (primary, export, delete) = match language {
        UiLanguage::ZhCn => (["全选(3)", "清空", "加标签", "移入文件夹", "批量编辑", "补全", "更多"], "导出", "删除"),
        UiLanguage::EnUs => (["All (3)", "Clear", "Tag", "Folder", "Bulk edit", "Enrich", "More"], "Export", "Delete"),
    };
    for label in primary.into_iter().chain((!narrow).then_some(export)).chain((!narrow).then_some(delete)) {
        let button = desk.toolbar_control(label, count, table);
        if desk.size.0 >= 1600.0 && scale == 100 {
            let center_offset = ((button.y0 + button.y1) - (count.y0 + count.y1)).abs() / 2.0;
            assert!(center_offset < 5.0, "{label} 应和计数同排：{button:?}, {count:?}");
        }
    }
    if narrow {
        assert!(table.width() < 420.0, "split table is not narrow: {table:?}");
    }
}

/// 中文双侧栏时，选中数量应保持单行。
#[test]
fn bulk_toolbar_1600_keeps_chinese_count_horizontal() {
    let desk = Desktop::open(1600.0, 900.0, UiLanguage::ZhCn, 100);
    desk.capture("1600-zh-100");
    check_toolbar(&desk, UiLanguage::ZhCn, 100, false);
}

/// 宽窗与 1280 窗口都容纳中英文操作。
#[test]
fn bulk_toolbar_controls_fit_scaled_and_wide_windows() {
    for (width, height, scale, lang) in [
        (1920.0, 1080.0, 100, UiLanguage::EnUs),
        (1280.0, 820.0, 125, UiLanguage::ZhCn),
        (1280.0, 820.0, 125, UiLanguage::EnUs),
    ] {
        let desk = Desktop::open(width, height, lang, scale);
        check_toolbar(&desk, lang, scale, false);
        desk.capture(&format!("{width}-{}-{scale}", lang.tag()));
    }
    let mut desk = Desktop::open(1280.0, 820.0, UiLanguage::ZhCn, 125);
    desk.split_library();
    check_toolbar(&desk, UiLanguage::ZhCn, 125, true);
    desk.capture("1280-zh-125-split");
}

/// 点击导出菜单仍使用勾选文献的范围。
#[test]
fn bulk_toolbar_export_menu_keeps_checked_scope() {
    let mut desk = Desktop::open(1280.0, 820.0, UiLanguage::ZhCn, 125);
    let count = horizontal_count(&desk, UiLanguage::ZhCn, 125);
    let table = desk.table_for(count);
    desk.click(desk.toolbar_control("导出", count, table));
    for item in ["复制 BibTeX", "复制 RIS", "导出 PDF"] { desk.menu_item(item); }
    desk.capture("1280-zh-125-export-menu");
    desk.click(desk.menu_item("保存到文件…"));
    assert!(desk.app.state.view.export_dialog_open);
    assert_eq!(desk.app.state.view.export_target, ExportTarget::Checked);
}

/// 在窄分栏打开更多菜单，验证删除必须确认。
#[test]
fn narrow_split_keeps_bulk_actions_and_delete_confirmation() {
    let mut desk = Desktop::open(1280.0, 820.0, UiLanguage::EnUs, 125);
    desk.split_library();
    check_toolbar(&desk, UiLanguage::EnUs, 125, true);
    desk.capture("1280-en-125-split");
    let checked = desk.app.state.view.gov.checked_ids.iter().next().unwrap().clone();
    open_delete_confirmation(&mut desk);
    assert_eq!(desk.app.state.view.gov.paper_delete, Some((false, vec![checked])));
    assert_eq!(desk.app.state.view.stats.total_active, 3);
    desk.click(desk.bounds("Cancel"));
    assert!(desk.app.state.view.gov.paper_delete.is_none());
    assert_eq!(desk.app.state.view.stats.trash_count, 0);
    open_delete_confirmation(&mut desk);
    let choice = desk.ctx.accessibility().nodes.iter().map(|(_, node)| node)
        .filter(|node| node.role() == Role::Button && node.label() == Some("Delete"))
        .filter_map(Node::bounds).find(|rect| rect.y0 > 260.0).expect("confirm delete");
    desk.click(choice);
    assert_eq!(desk.app.state.view.stats.trash_count, 1);
    assert_eq!(desk.app.state.view.stats.total_active, 2);
}

/// 从窄分栏的更多菜单进入删除确认。
fn open_delete_confirmation(desk: &mut Desktop) {
    let count = horizontal_count(desk, UiLanguage::EnUs, 125);
    let table = desk.table_for(count);
    desk.click(desk.toolbar_control("More", count, table));
    desk.menu_item("Export");
    desk.capture("1280-en-125-split-more-menu");
    desk.click(desk.menu_item("Move to Trash"));
}
