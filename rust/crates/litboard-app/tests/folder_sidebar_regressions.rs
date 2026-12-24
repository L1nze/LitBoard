//! 目录键盘和回收站保留期的隔离回归。

use cpui::{Context, Key, Offscreen};
use litboard_app::{AppState, LitBoardApp};
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_types::PaperId;
use litboard_ui::{GovAction, LibraryScope, SelectionAction, UiAction};
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

/// 目录焦点下的方向键应移动当前目录。
#[test]
fn down_moves_the_focused_folder() {
    litboard_ui::install_translations();
    let mut app = LitBoardApp::with_synthetic_count(12);
    let first = app.state.view.folders.iter().find(|f| f.parent_id.is_empty()).unwrap().id.clone();
    let next = app.state.view.folders.iter().find(|f| f.parent_id == first).unwrap().id.clone();
    app.state.dispatch(UiAction::SelectFolder(Some(first)));
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut target = Offscreen::new(1280., 820., 1.).unwrap();
    ctx.frame(&mut target, &mut app);
    ctx.input.push_key(Key::Down);
    ctx.frame(&mut target, &mut app);
    assert_eq!(app.state.view.selected_folder, Some(next));
}

/// 过期条目不进回收站，库内墓碑仍在。
#[test]
fn old_tombstone_is_hidden_without_removing_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let ws: WorkspaceSnapshot = serde_json::from_value(json!({"papers":[
        {"id":"old","title":"Old","deletedAt":now - 31 * 86_400_000},
        {"id":"fresh","title":"Fresh","deletedAt":now - 29 * 86_400_000}
    ]})).unwrap();
    WorkspaceService::open(dir.path(), dir.path()).unwrap().replace_all(ws).unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    app.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    assert_eq!(app.view.stats.trash_count, 1);
    assert_eq!(app.view.visible_papers[0].id.as_str(), "fresh");
    let reopened = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    assert_eq!(reopened.workspace().papers.len(), 2);
    assert_eq!(reopened.workspace().papers.iter().find(|p| p.id.as_str() == "old").unwrap().deleted_at, Some(now - 31 * 86_400_000));
}

/// 旧标记只应用于仍已删除的同库条目并可重复接收。
#[test]
fn verified_legacy_marks_are_idempotent_and_pruned_after_restore() {
    let now = now_millis();
    let dir = seed(json!({"papers":[
        {"id":"purged","title":"Purged","deletedAt":now - 5_000},
        {"id":"recent","title":"Recent","deletedAt":now},
        {"id":"active","title":"Active"},
        {"id":"stale","title":"Restored","sourceMeta":{"litboard.trashHiddenAt":now}}
    ]}));
    let ids = [id("purged"), id("purged"), id("active"), id("absent")];
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    assert_eq!(app.import_legacy_trash_marks(&ids).unwrap(), 1);
    assert_eq!(app.import_legacy_trash_marks(&ids).unwrap(), 0);
    drop(app);
    let mut reopened = AppState::open_library(dir.path(), dir.path()).unwrap();
    reopened.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    assert_eq!(reopened.view.stats.trash_count, 1);
    assert_eq!(reopened.view.visible_papers[0].id.as_str(), "recent");
    let service = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let papers = &service.workspace().papers;
    assert!(papers.iter().find(|p| p.id == id("stale")).unwrap().source_meta.is_empty());
    assert_eq!(papers.iter().find(|p| p.id == id("purged")).unwrap().deleted_at, Some(now - 5_000));
}

/// 永久删除冻结范围并保留题录、笔记墓碑和物理附件。
#[test]
fn clear_trash_keeps_sync_tombstones_and_protects_frozen_scope() {
    let now = now_millis();
    let dir = seed(json!({"papers":[
        {"id":"old","title":"Expired","deletedAt":now - 31 * 86_400_000},
        {"id":"recent","title":"Recent","deletedAt":now,"notes":"Attached"},
        {"id":"later","title":"To be trashed","relatedIds":["recent"]}
    ]}));
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    attach_sample(&dir, &mut app);
    app.dispatch(UiAction::Selection(SelectionAction::RequestTrashScope { permanent: true }));
    let (_, frozen) = app.view.gov.paper_delete.take().unwrap();
    assert_eq!(frozen, [id("recent")]);
    app.dispatch(UiAction::ConfirmDeletePaper(id("later")));
    app.dispatch(UiAction::Governance(GovAction::ConfirmDeletePapers { ids: frozen, permanent: true }));
    app.dispatch(UiAction::Undo);
    for paper in ["old", "recent"] {
        app.dispatch(UiAction::ConfirmDeletePaper(id(paper)));
        app.dispatch(UiAction::RestorePaper(id(paper)));
    }
    assert_trash_tombstones(&dir, now);
}

/// 写入合成附件并与待永久隐藏文献关联。
fn attach_sample(dir: &tempfile::TempDir, app: &mut AppState) {
    let mut service = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let mut paper = service.workspace().papers.iter().find(|p| p.id == id("recent")).unwrap().clone();
    let path = dir.path().join("synthetic.bin");
    std::fs::write(&path, b"synthetic attachment").unwrap();
    paper.attachments.push(serde_json::from_value(json!({"id":"dummy","kind":"file","path":path})).unwrap());
    service.upsert_paper(paper);
    service.save_incremental().unwrap().into_result().unwrap();
    *app = AppState::open_library(dir.path(), dir.path()).unwrap();
}

/// 重开核验过期与永久隐藏的墓碑均保留。
fn assert_trash_tombstones(dir: &tempfile::TempDir, now: i64) {
    let mut reopened = AppState::open_library(dir.path(), dir.path()).unwrap();
    reopened.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    assert_eq!(reopened.view.stats.trash_count, 1);
    assert_eq!(reopened.view.visible_papers[0].id, id("later"));
    let svc = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let ws = svc.workspace();
    assert_eq!(ws.papers.len(), 3);
    let recent = ws.papers.iter().find(|p| p.id == id("recent")).unwrap();
    let old = ws.papers.iter().find(|p| p.id == id("old")).unwrap();
    let later = ws.papers.iter().find(|p| p.id == id("later")).unwrap();
    assert!(recent.deleted_at.is_some_and(|at| at >= now));
    assert!(recent.notes.is_empty());
    assert_eq!(recent.attachments.len(), 1);
    assert_eq!(old.deleted_at, Some(now - 31 * 86_400_000));
    assert!(later.related_ids.is_empty());
    assert_eq!(ws.notes.len(), 1);
    assert_eq!(ws.notes[0].deleted_at, recent.deleted_at);
    assert_eq!(std::fs::read(dir.path().join("synthetic.bin")).unwrap(), b"synthetic attachment");
}

/// 用临时 SQLite 库装载合成数据。
fn seed(value: serde_json::Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let ws: WorkspaceSnapshot = serde_json::from_value(value).unwrap();
    WorkspaceService::open(dir.path(), dir.path()).unwrap().replace_all(ws).unwrap();
    dir
}

/// 生成合成文献目标。
fn id(value: &str) -> PaperId { PaperId::new(value).unwrap() }

/// 返回回收站样本的当前毫秒时间。
fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}
