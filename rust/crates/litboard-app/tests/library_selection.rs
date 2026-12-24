//! 旧版目录/文献多选和连续块拖动的隔离 SQLite 回归。

use litboard_app::AppState;
use litboard_model::WorkspaceSnapshot;
use litboard_types::PaperId;
use litboard_ui::{
    AddPaperDraft, FolderDropMode, GovAction, LibraryScope, SelectionAction, UiAction,
};

#[path = "library_selection/fixture.rs"]
mod fixture;
use fixture::{Fixture, folder, paper, selected, set, single, visible};
#[path = "library_selection/desktop.rs"]
mod desktop;

/// 单选只显示直接成员，多选按子树合并并清除旧勾选。
#[test]
fn ctrl_union_includes_descendants_but_plain_selection_is_direct() {
    let f = Fixture::new();
    let mut app = f.app();
    single(&mut app, "A");
    assert_eq!(visible(&app), set(&["pA"]));
    app.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    folder(&mut app, "B", true, false);
    assert!(app.view.gov.checked_ids.is_empty());
    assert_eq!(selected(&app), set(&["A", "B"]));
    assert_eq!(visible(&app), set(&["pA", "pA1", "pB", "pBoth"]));
    assert_eq!(app.view.selected_folder.as_deref(), Some("A"));
    folder(&mut app, "A", true, false);
    assert_eq!(selected(&app), set(&["B"]));
    assert_eq!(app.view.selected_folder.as_deref(), Some("B"));
    folder(&mut app, "B", true, false);
    assert!(selected(&app).is_empty() && app.view.selected_folder.is_none());
    assert_eq!(app.view.visible_papers.len(), 6);
}

/// 范围选择跳过折叠子目录并保持既有锚点。
#[test]
fn visible_range_skips_collapsed_children_and_keeps_anchor() {
    let f = Fixture::new();
    let mut app = f.app();
    single(&mut app, "A");
    folder(&mut app, "C", false, true);
    assert_eq!(selected(&app), set(&["A", "B", "C"]));
    assert_eq!(app.view.folder_selection_anchor.as_deref(), Some("A"));
    app.view.expanded_folders.insert("A".into());
    folder(&mut app, "B", false, true);
    assert_eq!(selected(&app), set(&["A", "A1", "A2", "B"]));
    single(&mut app, "C");
    folder(&mut app, "A1", true, false);
    folder(&mut app, "B", true, true);
    assert_eq!(selected(&app), set(&["A1", "A2", "B", "C"]));
    assert_eq!(app.view.selected_folder.as_deref(), Some("C"));
    folder(&mut app, "C", true, false);
    assert_eq!(app.view.selected_folder.as_deref(), Some("A1"));
}

/// 验证新增、重命名及删除后的主选择和筛选清理。
#[test]
fn primary_target_survives_rename_and_falls_back_after_deletion() {
    let f = Fixture::new();
    let mut app = f.app();
    single(&mut app, "C");
    folder(&mut app, "B", true, false);
    folder(&mut app, "A", true, false);
    assert_added_to_primary(&f, &mut app);
    app.dispatch(UiAction::Governance(GovAction::RenameFolder {
        id: "C".into(),
        name: "Renamed".into(),
    }));
    assert_eq!(app.view.selected_folder.as_deref(), Some("C"));
    app.dispatch(UiAction::DeleteFolder("C".into()));
    assert_eq!(selected(&app), set(&["A", "B"]));
    assert_eq!(app.view.selected_folder.as_deref(), Some("B"));
    assert_selection_reset(&mut app);
}

/// 在多选状态下新增文献仍归入主目录。
fn assert_added_to_primary(f: &Fixture, app: &mut AppState) {
    app.dispatch(UiAction::SubmitAddPaper(AddPaperDraft {
        title: "New in primary".into(),
        ..Default::default()
    }));
    let added = f
        .snapshot()
        .papers
        .into_iter()
        .find(|p| p.title == "New in primary")
        .unwrap();
    assert_eq!(added.folder_ids, ["C"]);
}

/// 清除筛选或切换范围时清除目录选择。
fn assert_selection_reset(app: &mut AppState) {
    app.dispatch(UiAction::ClearAllFilters);
    assert!(
        selected(app).is_empty()
            && app.view.selected_folder.is_none()
            && app.view.folder_selection_anchor.is_none()
    );
    single(app, "A");
    folder(app, "B", true, false);
    app.dispatch(UiAction::SelectScope(LibraryScope::Recent));
    assert!(selected(app).is_empty() && app.view.selected_folder.is_none());
}

/// 通过真实选择操作拖动指定目录块。
fn move_folders(
    app: &mut AppState,
    ids: &[&str],
    target: Option<&str>,
    mode: FolderDropMode,
) -> litboard_app::DispatchEffects {
    app.dispatch(UiAction::Selection(SelectionAction::MoveFolders {
        source_ids: ids.iter().map(|id| (*id).into()).collect(),
        target_id: target.map(str::to_owned),
        mode,
    }))
}
/// 获取指定父级存活子目录的持久化顺序。
fn children(ws: &WorkspaceSnapshot, parent: &str) -> Vec<String> {
    let mut children: Vec<_> = ws
        .folders
        .iter()
        .filter(|f| f.parent_id == parent && f.deleted_at.is_none())
        .collect();
    children.sort_by_key(|f| f.sort_index);
    children.into_iter().map(|f| f.id.clone()).collect()
}

/// 多目录拖动保持树顺序并生成单次撤销记录。
#[test]
fn multi_drag_uses_tree_order_renumbers_and_undoes_once() {
    let f = Fixture::new();
    let before = f.snapshot();
    let mut app = f.app();
    move_folders(&mut app, &["A2", "A1"], Some("B"), FolderDropMode::After);
    let after = f.snapshot();
    assert_eq!(children(&after, ""), ["A", "B", "A1", "A2", "C"]);
    assert!(children(&after, "A").is_empty());
    assert_eq!(f.app().view.folders.len(), 5);
    app.dispatch(UiAction::Undo);
    assert_eq!(f.snapshot(), before);
    assert!(!app.view.can_undo);
    app.dispatch(UiAction::Redo);
    assert_eq!(f.snapshot(), after);
}

/// 验证移动根节点时去除重复后代、拒绝循环和无效落点。
#[test]
fn multi_drag_sanitizes_descendants_rejects_cycles_and_noops() {
    let f = Fixture::new();
    let before = f.snapshot();
    let mut app = f.app();
    move_folders(
        &mut app,
        &["A", "A1", "B"],
        Some("A2"),
        FolderDropMode::Inside,
    );
    move_folders(&mut app, &["C"], Some("B"), FolderDropMode::After);
    assert_eq!(f.snapshot(), before);
    assert!(!app.view.can_undo);
    move_folders(
        &mut app,
        &["A1", "A", "invalid"],
        Some("C"),
        FolderDropMode::Before,
    );
    let after = f.snapshot();
    assert_eq!(children(&after, ""), ["B", "A", "C"]);
    assert_eq!(children(&after, "A"), ["A1", "A2"]);
    move_folders(&mut app, &["A1"], None, FolderDropMode::RootEnd);
    assert_eq!(children(&f.snapshot(), ""), ["B", "A", "C", "A1"]);
    assert_eq!(children(&f.snapshot(), "A"), ["A2"]);
}

/// 文献修饰键使用排序后的主行范围和稳定选择锚点。
#[test]
fn paper_ctrl_shift_and_additive_ranges_use_sorted_main_rows() {
    let f = Fixture::new();
    let mut app = f.app();
    let ids = main_ids(&app);
    paper(&mut app, &ids[0], false, false);
    paper(&mut app, &ids[2], true, false);
    assert_eq!(app.view.gov.checked_ids.len(), 2);
    paper(&mut app, &ids[4], false, true);
    assert_eq!(
        app.view.gov.checked_ids,
        ids[2..=4].iter().cloned().collect()
    );
    paper(&mut app, &ids[0], true, true);
    assert_eq!(
        app.view.gov.checked_ids,
        ids[..=4].iter().cloned().collect()
    );
    paper(&mut app, &ids[0], true, false);
    assert!(!app.view.gov.checked_ids.contains(&ids[0]));
    assert_eq!(app.view.paper_selection_anchor.as_ref(), Some(&ids[0]));
    paper(&mut app, &ids[5], false, false);
    assert_eq!(
        app.view.gov.checked_ids,
        [ids[5].clone()].into_iter().collect()
    );
}

/// 取得当前可见主行的排序 ID。
fn main_ids(app: &AppState) -> Vec<PaperId> {
    app.view
        .visible_papers
        .iter()
        .map(|p| p.id.clone())
        .collect()
}

/// 批量文献拖动命中明确目标目录且一次撤销。
#[test]
fn batch_paper_drop_targets_explicit_folder_and_one_undo() {
    let f = Fixture::new();
    let before = f.snapshot();
    let mut app = f.app();
    single(&mut app, "A");
    folder(&mut app, "B", true, false);
    let ids = ["pA", "pB"]
        .into_iter()
        .map(|id| PaperId::new(id).unwrap())
        .collect();
    app.dispatch(UiAction::Selection(SelectionAction::DropPapersToFolder {
        ids,
        folder: "C".into(),
        remove_from: None,
    }));
    let after = f.snapshot();
    assert_eq!(memberships(&after, "pA"), ["A", "C"]);
    assert_eq!(memberships(&after, "pB"), ["B", "C"]);
    assert_eq!(app.view.selected_folder.as_deref(), Some("A"));
    app.dispatch(UiAction::Undo);
    assert_eq!(f.snapshot(), before);
    assert!(!app.view.can_undo);
}

/// 读取快照中给定文献的实际文件夹归属。
fn memberships<'a>(ws: &'a WorkspaceSnapshot, id: &str) -> &'a [String] {
    &ws.papers
        .iter()
        .find(|p| p.id.as_str() == id)
        .unwrap()
        .folder_ids
}
