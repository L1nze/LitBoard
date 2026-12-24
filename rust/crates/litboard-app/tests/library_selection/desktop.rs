//! CPUI 离屏真实点击修饰键和拖动载荷验证。

#[path = "desktop_folders.rs"]
mod folders;
#[path = "desktop_folder_motion.rs"]
mod folder_motion;

use super::{Fixture, children, memberships, selected, set};
use cpui::{Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_ui::{LibraryScope, UiAction, install_translations, litboard_light_theme};

struct Desktop {
    app: LitBoardApp,
    ctx: Context,
    target: Offscreen,
}

impl Desktop {
    /// 使用隔离库创建离屏桌面并完成初始渲染。
    fn new(f: &Fixture) -> Self {
        install_translations();
        let mut this = Self {
            app: LitBoardApp::open_library(f.0.path(), f.0.path()).unwrap(),
            ctx: Context::new(litboard_light_theme()),
            target: Offscreen::new(1480., 900., 1.).unwrap(),
        };
        this.render();
        this
    }

    /// 连续渲染三帧以稳定界面状态。
    fn render(&mut self) {
        for _ in 0..3 {
            self.frame();
        }
    }
    /// 驱动一次实际 CPUI 帧。
    fn frame(&mut self) {
        self.ctx.frame(&mut self.target, &mut self.app);
    }

    /// 从可访问性树定位可用控件中心。
    fn point(&self, label: &str) -> (f32, f32) {
        let tree = self.ctx.accessibility();
        let rect = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.label() == Some(label) || n.value() == Some(label))
            .filter_map(|(_, n)| n.bounds())
            .find(|r| r.x1 > r.x0 && r.y1 > r.y0)
            .unwrap_or_else(|| panic!("missing control {label}"));
        (
            ((rect.x0 + rect.x1) / 2.) as f32,
            ((rect.y0 + rect.y1) / 2.) as f32,
        )
    }

    /// 获取当前勾选文献的 ID 集合。
    fn checked(&self) -> std::collections::BTreeSet<&str> {
        self.app
            .state
            .view
            .gov
            .checked_ids
            .iter()
            .map(|id| id.as_str())
            .collect()
    }

    /// 发送带 Ctrl/Shift 的真实鼠标按下和释放。
    fn click(&mut self, label: &str, ctrl: bool, shift: bool) {
        self.ctx.input.pointer = Some(self.point(label));
        self.ctx.input.command = ctrl;
        self.ctx.input.shift = shift;
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.frame();
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.frame();
        self.ctx.input.command = false;
        self.ctx.input.shift = false;
        self.render();
    }

    /// 发起普通拖放。
    fn drag(&mut self, source: &str, target: &str) {
        self.drag_with_shift(source, target, false);
    }

    /// 逐帧模拟拖动阈值、落点及修饰键状态。
    fn drag_with_shift(&mut self, source: &str, target: &str, shift: bool) {
        self.ctx.input.shift = shift;
        let from = self.point(source);
        let to = self.point(target);
        self.ctx.input.pointer = Some(from);
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.frame();
        self.ctx.input.pointer = Some((from.0 + 15., from.1));
        self.frame();
        self.ctx.input.pointer = Some(to);
        self.frame();
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.frame();
        self.ctx.input.shift = false;
        self.render();
    }
}

/// 离屏真实目录选择、键盘焦点、连续块拖放及撤销。
#[test]
fn actual_folder_click_and_multi_drag_use_selected_nodes() {
    let f = Fixture::new();
    let mut desktop = Desktop::new(&f);
    desktop.click("Folder A", false, false);
    desktop.click("Folder C", true, false);
    assert_eq!(selected(&desktop.app.state), set(&["A", "C"]));
    let before_delete = f.snapshot();
    desktop.ctx.input.push_key(cpui::Key::Delete);
    desktop.frame();
    assert!(desktop.app.state.view.gov.paper_delete.is_none());
    assert!(desktop.app.state.view.gov.folder_delete.is_some());
    desktop.render();
    desktop.ctx.input.push_key(cpui::Key::Escape);
    desktop.render();
    assert!(desktop.app.state.view.gov.folder_delete.is_none());
    assert_eq!(f.snapshot(), before_delete);
    desktop.click("Folder B", true, true);
    assert_eq!(selected(&desktop.app.state), set(&["A", "B", "C"]));
    desktop.click("Folder B", true, false);
    desktop.drag("Folder A", "Folder B");
    let ws = f.snapshot();
    assert_eq!(children(&ws, "B"), ["A", "C"]);
    assert_eq!(children(&ws, "A"), ["A1", "A2"]);
    assert_eq!(desktop.app.state.view.selected_folder.as_deref(), Some("A"));
    desktop.app.state.dispatch(UiAction::Undo);
    assert_eq!(children(&f.snapshot(), ""), ["A", "B", "C"]);
}

/// 离屏验证文献修饰键选择及勾选集合随拖动转移。
#[test]
fn actual_paper_click_range_and_drag_group() {
    let f = Fixture::new();
    let mut desktop = Desktop::new(&f);
    desktop.click("Paper Alpha", false, false);
    desktop.click("Paper Beta", true, false);
    let actual = desktop.checked();
    assert_eq!(set(&["pA", "pB"]), actual);
    desktop.click("Paper Child", false, true);
    let actual = desktop.checked();
    assert_eq!(set(&["pA1", "pB"]), actual);
    desktop.click("Paper Alpha", true, true);
    let actual = desktop.checked();
    assert_eq!(set(&["pA", "pA1", "pB"]), actual);
    desktop.drag("Paper Beta", "Folder C");
    assert_dragged_group(&f, &mut desktop);
}

/// 校验勾选组全部落入目标并能一次撤销。
fn assert_dragged_group(f: &Fixture, desktop: &mut Desktop) {
    let ws = f.snapshot();
    for id in ["pA", "pA1", "pB"] {
        assert!(memberships(&ws, id).contains(&"C".into()));
    }
    desktop
        .app
        .state
        .dispatch(UiAction::SelectScope(LibraryScope::All));
    desktop.app.state.dispatch(UiAction::Undo);
    assert_eq!(memberships(&f.snapshot(), "pB"), ["B"]);
}

/// Shift 拖放仅从单目录视图中移除原归属。
#[test]
fn shift_transfer_only_removes_a_single_viewed_folder() {
    let f = Fixture::new();
    let mut desktop = Desktop::new(&f);
    desktop.click("Folder A", false, false);
    desktop.drag_with_shift("Paper Alpha", "Folder C", true);
    assert_eq!(paper_memberships(&f, "pA"), ["C"]);
    desktop.app.state.dispatch(UiAction::Undo);
    desktop.render();
    desktop.click("Folder B", true, false);
    desktop.drag_with_shift("Paper Alpha", "Folder C", true);
    assert_eq!(paper_memberships(&f, "pA"), ["A", "C"]);
}

/// 重开隔离库并读取指定文献的归属列表。
fn paper_memberships(f: &Fixture, id: &str) -> Vec<String> {
    f.snapshot()
        .papers
        .into_iter()
        .find(|p| p.id.as_str() == id)
        .unwrap()
        .folder_ids
}

/// 拖入回收站冻结勾选目标，Escape 取消后数据库无变化。
#[test]
fn dragging_checked_rows_to_trash_still_requires_confirmation() {
    let f = Fixture::new();
    let before = f.snapshot();
    let mut desktop = Desktop::new(&f);
    desktop.click("Paper Alpha", false, false);
    desktop.click("Paper Beta", true, false);
    desktop.drag("Paper Alpha", "回收站");
    let (_, ids) = desktop
        .app
        .state
        .view
        .gov
        .paper_delete
        .as_ref()
        .expect("drag confirmation");
    assert_eq!(
        ids.iter()
            .map(|id| id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        set(&["pA", "pB"])
    );
    assert_eq!(f.snapshot(), before);
    desktop.ctx.input.push_key(cpui::Key::Escape);
    desktop.frame();
    desktop.render();
    assert!(desktop.app.state.view.gov.paper_delete.is_none());
    assert_eq!(f.snapshot(), before);
}
