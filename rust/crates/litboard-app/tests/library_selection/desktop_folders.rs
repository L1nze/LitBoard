//! 离屏验证目录键盘、右键、删除保护与选择器回传。

use super::{Desktop, Fixture, children, memberships, selected, set};
use cpui::{FileDialogKind, Key};
use litboard_ui::{GovAction, LibraryScope, UiAction};
use std::time::{Duration, Instant};

impl Desktop {
    /// 通过实际次键事件打开目标行菜单。
    fn right_click(&mut self, label: &str) {
        self.ctx.input.pointer = Some(self.point(label));
        self.ctx.input.secondary = true;
        self.frame();
        self.render();
    }

    /// 发送目录键盘操作并稳定弹窗或树布局。
    fn key(&mut self, key: Key, shift: bool) {
        self.ctx.input.shift = shift;
        self.ctx.input.push_key(key);
        self.frame();
        self.ctx.input.shift = false;
        self.render();
    }

    /// 点击菜单按钮并截取原生选择器请求。
    fn click_import(&mut self) -> cpui::Id {
        self.ctx.input.pointer = Some(self.point("在此导入文件夹…"));
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.frame();
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        let result = self.ctx.frame(&mut self.target, &mut self.app);
        let (id, request) = result.file_dialog.expect("folder picker request");
        assert_eq!(request.kind, FileDialogKind::OpenFolder);
        id
    }
}

/// 方向键沿可见树导航，F2 与 Enter 处理焦点行。
#[test]
fn folder_keyboard_uses_visible_focus_and_keeps_range_anchor() {
    let f = Fixture::new();
    let mut ui = Desktop::new(&f);
    ui.click("Folder A", false, false);
    ui.key(Key::Right, false);
    assert!(ui.app.state.view.expanded_folders.contains("A"));
    ui.key(Key::Right, false);
    assert_eq!(ui.app.state.view.selected_folder.as_deref(), Some("A1"));
    ui.key(Key::Down, true);
    assert_eq!(selected(&ui.app.state), set(&["A1", "A2"]));
    ui.key(Key::F2, false);
    let review = ui.app.state.view.gov.folder_rename.as_ref().unwrap();
    assert_eq!((review.0.as_str(), review.1.as_str()), ("A2", "Folder A2"));
    ui.key(Key::Escape, false);
    ui.key(Key::Enter, false);
    assert_eq!(ui.app.state.view.selected_folder.as_deref(), Some("A2"));
    assert!(selected(&ui.app.state).is_empty());
    ui.key(Key::Left, false);
    assert_eq!(ui.app.state.view.selected_folder.as_deref(), Some("A"));
    ui.key(Key::Left, false);
    assert!(!ui.app.state.view.expanded_folders.contains("A"));
    ui.key(Key::Down, false);
    assert_eq!(ui.app.state.view.selected_folder.as_deref(), Some("B"));
}

/// Tab 可以到达目录树并从首个根目录开始。
#[test]
fn tab_enters_the_folder_tree() {
    let f = Fixture::new();
    let mut ui = Desktop::new(&f);
    for _ in 0..20 {
        ui.key(Key::Tab, false);
        if ui.app.state.view.folder_has_focus { break; }
    }
    assert!(ui.app.state.view.folder_has_focus);
    ui.key(Key::Down, false);
    assert_eq!(ui.app.state.view.selected_folder.as_deref(), Some("A"));
    ui.key(Key::Down, false);
    assert_eq!(ui.app.state.view.selected_folder.as_deref(), Some("B"));
}

/// 验证跨父目录删除确认、取消、重开与一次撤销。
#[test]
fn folder_context_batch_removes_only_folders_with_one_undo() {
    let f = Fixture::new();
    let before = f.snapshot();
    let mut ui = cross_parent_menu(&f);
    assert_eq!(ui.app.state.view.gov.folder_delete.as_ref().unwrap().target_ids.len(), 2);
    assert!(ui.app.state.view.gov.paper_delete.is_none());
    ui.key(Key::Escape, false);
    assert_eq!(f.snapshot(), before);
    ui.right_click("Folder A1");
    ui.click("删除 2 个文件夹", false, false);
    ui.click("删除", false, false);
    let after = f.snapshot();
    assert_eq!(children(&after, ""), ["A", "C"]);
    assert_eq!(children(&after, "A"), ["A2"]);
    assert_eq!(after.papers.len(), before.papers.len());
    assert_eq!(after.notes, before.notes);
    assert!(memberships(&after, "pA1").is_empty());
    assert_eq!(memberships(&after, "pBoth"), ["A2"]);
    ui.app.state.dispatch(UiAction::Undo);
    let reopened = f.snapshot();
    assert_eq!(children(&reopened, ""), ["A", "B", "C"]);
    assert_eq!(children(&reopened, "A"), ["A1", "A2"]);
    assert_eq!(memberships(&reopened, "pBoth"), ["A2", "B"]);
    assert!(!ui.app.state.view.can_undo);
}

/// 打开跨父目录的真实批删确认框。
fn cross_parent_menu(f: &Fixture) -> Desktop {
    let mut ui = Desktop::new(f);
    ui.click("Folder A", false, false);
    ui.key(Key::Right, false);
    ui.click("Folder A1", false, false);
    ui.click("Folder B", true, false);
    ui.right_click("Folder A1");
    ui.click("删除 2 个文件夹", false, false);
    ui
}

/// 外部并发改动会让整组目录删除失败。
#[test]
fn folder_batch_conflict_preserves_the_complete_group() {
    let f = Fixture::new();
    let mut ui = cross_parent_menu(&f);
    f.app().dispatch(UiAction::Governance(GovAction::RenameFolder { id: "B".into(), name: "Changed by other connection".into() }));
    let external = f.snapshot();
    ui.click("删除", false, false);
    assert_eq!(f.snapshot(), external);
    assert!(!ui.app.state.view.can_undo);
    assert!(ui.app.state.view.gov.folder_delete.is_none());
    assert!(ui.app.state.view.status_banner.as_deref().is_some_and(|text| text.contains("冲突")));
}

/// 目标选择固定在右键目录，取消会消费原请求。
#[test]
fn folder_import_menu_opens_picker_and_freezes_the_destination() {
    let f = Fixture::new();
    let before = f.snapshot();
    let source = f.0.path().join("Local incoming");
    std::fs::create_dir(&source).unwrap();
    let file = source.join("Synthetic article.pdf");
    let page = litboard_pdf_sys::SamplePageSpec::new(595., 842., &["Synthetic article"]);
    std::fs::write(file, litboard_pdf_sys::build_sample_pdf("Synthetic article", &[page], &[])).unwrap();
    let mut ui = Desktop::new(&f);
    ui.right_click("Folder A");
    let first = ui.click_import();
    ui.ctx.input.file_dialog = Some((first, vec![]));
    ui.frame();
    ui.app.state.complete_folder_import_dialog(vec![source.clone()]).unwrap();
    assert!(!ui.app.state.view.integrations.folder_import_running);
    assert_eq!(f.snapshot(), before);
    ui.right_click("Folder B");
    let id = ui.click_import();
    ui.app.state.dispatch(UiAction::SelectFolder(Some("C".into())));
    ui.ctx.input.file_dialog = Some((id, vec![source]));
    ui.frame();
    finish_import(&mut ui);
    let ws = f.snapshot();
    assert_eq!(ws.folders.len(), before.folders.len() + 1);
    assert_eq!(ws.papers.len(), before.papers.len() + 1);
    let imported = ws.folders.iter().find(|folder| folder.name == "Local incoming").unwrap();
    assert_eq!(imported.parent_id, "B");
    assert!(ws.papers.iter().any(|p| p.folder_ids.contains(&imported.id)));
}

/// 驱动合成导入至结果落库。
fn finish_import(ui: &mut Desktop) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while ui.app.state.view.integrations.folder_import_running && Instant::now() < deadline {
        ui.app.state.poll_folder_import();
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(!ui.app.state.view.integrations.folder_import_running);
    let summary = ui.app.state.view.status_banner.as_deref().unwrap_or_default();
    assert!(summary.starts_with("文件夹导入完成（1/1）") && summary.contains("新增 1 篇、匹配 0 篇"), "{summary}");
}

/// 原生回传时拒绝已被其他连接删除的目录。
#[test]
fn folder_picker_does_not_fall_back_when_target_was_deleted() {
    let f = Fixture::new();
    let mut ui = Desktop::new(&f);
    ui.right_click("Folder B");
    let request = ui.click_import();
    f.app().dispatch(UiAction::DeleteFolder("B".into()));
    ui.ctx.input.file_dialog = Some((request, vec![f.0.path().join("unused")]));
    ui.frame();
    assert!(!ui.app.state.view.integrations.folder_import_running);
    assert!(ui.app.state.view.status_banner.as_deref().is_some_and(|text| text.contains("目标文件夹已不存在")));
    assert_eq!(children(&f.snapshot(), ""), ["A", "C"]);
}

/// 文件夹图谱使用该行直属活跃文献。
#[test]
fn folder_graph_context_button_uses_direct_members() {
    let f = Fixture::new();
    let mut ui = Desktop::new(&f);
    ui.click("Folder C", false, false);
    ui.right_click("Folder A");
    ui.click("构建引文网络", false, false);
    assert_eq!(ui.app.state.view.integrations.graph.seed_paper_ids, ["pA"]);
}

/// 内置视图图谱范围与表格临时搜索独立。
#[test]
fn unfiled_graph_context_button_uses_its_scope() {
    let f = Fixture::new();
    let mut ui = Desktop::new(&f);
    ui.app.state.dispatch(UiAction::SearchChanged("never-matches".into()));
    ui.render();
    ui.right_click("未分类");
    ui.click("构建引文网络", false, false);
    assert_eq!(ui.app.state.view.integrations.graph.seed_paper_ids, ["pUnfiled"]);
}

/// 内置回收站菜单确认和恢复均作用于整个范围。
#[test]
fn trash_scope_menu_confirms_frozen_whole_scope() {
    let f = Fixture::new();
    let mut ui = Desktop::new(&f);
    trash_papers(&mut ui);
    ui.right_click("回收站");
    assert_eq!(ui.app.state.view.scope, LibraryScope::Trash);
    ui.click("清空回收站", false, false);
    assert_eq!(ui.app.state.view.gov.paper_delete.as_ref().unwrap().1.len(), 2);
    ui.key(Key::Escape, false);
    assert_eq!(ui.app.state.view.stats.trash_count, 2);
    ui.right_click("回收站");
    ui.click("恢复全部", false, false);
    assert_eq!(ui.app.state.view.gov.paper_batch_review.as_ref().unwrap().ids.len(), 2);
    ui.click("确认应用", false, false);
    assert_eq!(ui.app.state.view.stats.trash_count, 0);
    assert_eq!(ui.app.state.view.stats.total_active, 6);
    trash_papers(&mut ui);
    ui.right_click("回收站");
    ui.click("清空回收站", false, false);
    ui.click("删除", false, false);
    assert_eq!(ui.app.state.view.stats.trash_count, 0);
    assert_eq!(f.snapshot().papers.len(), 6);
}

/// 将两篇合成文献送入回收站。
fn trash_papers(ui: &mut Desktop) {
    for id in ["pA", "pB"] {
        ui.app.state.dispatch(UiAction::ConfirmDeletePaper(litboard_types::PaperId::new(id).unwrap()));
    }
    ui.render();
}

/// 多次键盘移动会滚动到原本离屏的目录。
#[test]
fn folder_keyboard_reveals_an_offscreen_row() {
    let f = Fixture::new();
    let mut state = f.app();
    for n in 0..36 {
        state.dispatch(UiAction::CreateFolder { name: format!("Extra {n}"), parent_id: String::new() });
    }
    let mut ui = Desktop::new(&f);
    ui.click("Folder A", false, false);
    let original_y = ui.point("Folder A").1;
    for _ in 0..38 { ui.key(Key::Down, false); }
    assert_eq!(ui.app.state.view.folders.last().map(|f| &f.id), ui.app.state.view.selected_folder.as_ref());
    let last_y = ui.point("Extra 35").1;
    assert!((original_y..900.).contains(&last_y), "focused row is outside the window: {last_y}");
}

/// 折叠的有效嵌套目标在拖住时自动展开。
#[test]
fn dragging_over_collapsed_folder_opens_it_before_release() {
    let f = Fixture::new();
    let mut ui = Desktop::new(&f);
    let from = ui.point("Folder C");
    let to = ui.point("Folder A");
    ui.ctx.input.pointer = Some(from);
    ui.ctx.input.pressed = true;
    ui.ctx.input.down = true;
    ui.frame();
    ui.ctx.input.pointer = Some((from.0 + 15., from.1));
    ui.frame();
    ui.ctx.input.pointer = Some(to);
    ui.render();
    assert!(!ui.app.state.view.expanded_folders.contains("A"));
    std::thread::sleep(Duration::from_millis(640));
    ui.frame();
    assert!(ui.app.state.view.expanded_folders.contains("A"));
    assert_eq!(children(&f.snapshot(), ""), ["A", "B", "C"]);
}
