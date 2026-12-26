//! 验证阅读进度主连接写入、软删除冲突回滚与一键重载恢复。

use crate::state::AppState;
use crate::tools_bridge::empty_reader_tab;
use litboard_library::WorkspaceService;
use litboard_types::PaperId;
use litboard_ui::{GovAction, LibraryScope, UiAction};
use serde_json::json;
use std::path::{Path, PathBuf};

/// 创建带两篇种子文献的隔离 SQLite 库。
fn seeded_app() -> (tempfile::TempDir, PathBuf, PathBuf, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let (cfg, lib) = (dir.path().join("cfg"), dir.path().join("lib"));
    let mut svc = WorkspaceService::open(&cfg, &lib).unwrap();
    let ws = json!({"papers":[
        {"id":"p1","title":"Alpha","attachments":[{"id":"a1","kind":"pdf","fileName":"a.pdf","path":"a.pdf","addedAt":1}]},
        {"id":"p2","title":"Beta","attachments":[{"id":"a2","kind":"pdf","fileName":"b.pdf","path":"b.pdf","addedAt":1}]}
    ]});
    svc.replace_all(serde_json::from_value(ws).unwrap()).unwrap();
    drop(svc);
    let app = AppState::open_library(&cfg, &lib).unwrap();
    (dir, cfg, lib, app)
}

/// 通过独立连接修改文献标题以制造外部冲突。
fn mutate_externally(cfg: &Path, lib: &Path, paper_id: &str, title: &str) {
    let mut other = WorkspaceService::open(cfg, lib).unwrap();
    let mut paper = other.workspace().papers.iter().find(|p| p.id.as_str() == paper_id).unwrap().clone();
    paper.title = title.into();
    paper.updated_at += 100;
    other.upsert_paper(paper);
    other.save_incremental().unwrap().into_result().unwrap();
}

/// 统计工作区内存中的回收站文献数。
fn memory_trash_count(app: &AppState) -> usize {
    app.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_some()).count()
}

/// 验证保存阅读位置复用主连接且不递增 data_version。
#[test]
fn save_tab_position_keeps_data_version_unchanged() {
    let (_dir, cfg, lib, mut app) = seeded_app();
    let paper = app.workspace_ref().papers[0].clone();
    let mut tab = empty_reader_tab(&paper, "tab_p1".into(), "Alpha".into(), "PDF", None);
    tab.attachment_id = "a1".into();
    tab.page_count = 10;
    tab.page_index = 4;
    tab.zoom_pct = 135;
    app.view.reader_tabs.push(tab.clone());
    let before = app.library.as_ref().unwrap().data_version().unwrap();
    app.save_tab_position_checked("tab_p1").unwrap();
    let after = app.library.as_ref().unwrap().data_version().unwrap();
    assert_eq!(before, after, "主连接写入阅读位置不应触发跨连接 data_version 变化");
    app.memory_readpos.clear();
    let loaded = app.tab_position(&tab).expect("saved readpos");
    assert_eq!((loaded.page, loaded.zoom), (4, 135));
    let raw = WorkspaceService::open(&cfg, &lib).unwrap().get_read_position("readpos:p1:a1").unwrap().unwrap();
    assert_eq!(raw["page"], json!(5));
    assert_eq!(raw["scale"], json!(1.35));
}

/// 验证单篇软删除冲突时回滚内存并可通过重载恢复。
#[test]
fn soft_delete_conflict_rolls_back_and_reload_recovers() {
    let (_dir, cfg, lib, mut app) = seeded_app();
    mutate_externally(&cfg, &lib, "p1", "Alpha Remote");
    let fx = app.dispatch(UiAction::ConfirmDeletePaper(PaperId::new("p1").unwrap()));
    assert!(fx.toast.as_deref().unwrap_or_default().contains("LITBOARD_CONFLICT"));
    assert!(app.view.status_banner.as_deref().unwrap_or_default().contains("LITBOARD_CONFLICT"));
    assert_eq!(memory_trash_count(&app), 0);
    assert_eq!(app.view.stats.trash_count, 0);
    assert!(!app.has_unsaved_library_changes());
    let fx = app.dispatch(UiAction::ReloadLibrary);
    assert_eq!(fx.toast.as_deref(), Some("已从数据库重新加载最新记录"));
    assert!(!app.view.reload_confirm_open);
    assert!(!app.view.dirty && !app.lifecycle.dirty && app.view.status_banner.is_none());
    assert!(app.view.visible_papers.iter().any(|p| p.id.as_str() == "p1" && p.title == "Alpha Remote"));
}

/// 验证批量软删除冲突同样完整回滚且不污染回收站。
#[test]
fn bulk_soft_delete_conflict_rolls_back_trash() {
    let (_dir, cfg, lib, mut app) = seeded_app();
    mutate_externally(&cfg, &lib, "p2", "Beta Remote");
    app.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    let fx = app.dispatch(UiAction::Governance(GovAction::BulkSoftDelete));
    assert!(fx.toast.as_deref().unwrap_or_default().contains("LITBOARD_CONFLICT"));
    assert_eq!(memory_trash_count(&app), 0);
    assert_eq!(app.view.stats.trash_count, 0);
    app.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    assert!(app.view.visible_papers.is_empty());
    let fx = app.dispatch(UiAction::ReloadLibrary);
    assert_eq!(fx.toast.as_deref(), Some("已从数据库重新加载最新记录"));
    assert!(app.workspace_ref().papers.iter().any(|p| p.id.as_str() == "p2" && p.title == "Beta Remote"));
}

/// 验证同步进行中拒绝执行一键重载，结束后可恢复重载。
#[test]
fn reload_library_is_blocked_while_sync_active() {
    let (_dir, cfg, lib, mut app) = seeded_app();
    mutate_externally(&cfg, &lib, "p1", "Alpha Synced");
    let rev = app.workspace_revision().unwrap();
    app.settings_rt.bg.sync_revision = Some(rev);
    let fx = app.dispatch(UiAction::ReloadLibrary);
    assert!(fx.toast.as_deref().unwrap_or_default().contains("进行中"));
    assert!(app.workspace_ref().papers.iter().any(|p| p.id.as_str() == "p1" && p.title == "Alpha"));
    app.settings_rt.bg.sync_revision = None;
    let fx = app.dispatch(UiAction::ReloadLibrary);
    assert_eq!(fx.toast.as_deref(), Some("已从数据库重新加载最新记录"));
    assert!(app.workspace_ref().papers.iter().any(|p| p.id.as_str() == "p1" && p.title == "Alpha Synced"));
}

/// 验证笔记草稿在取消后保留，只在确认后丢弃。
#[test]
fn reload_request_keeps_unsaved_note() {
    let (_dir, cfg, lib, mut app) = seeded_app();
    mutate_externally(&cfg, &lib, "p1", "Alpha Remote");
    app.dispatch(UiAction::ConfirmDeletePaper(PaperId::new("p1").unwrap()));
    let conflict = app.view.status_banner.clone();
    app.view.new_note_paper_id = Some(PaperId::new("p1").unwrap());
    app.view.new_note_content = "unsaved note".into();
    app.dispatch(UiAction::ConfirmReloadLibrary);
    assert_eq!(app.view.new_note_content, "unsaved note");
    app.dispatch(UiAction::ReloadLibrary);
    assert_eq!(app.view.new_note_content, "unsaved note");
    assert!(app.view.reload_confirm_open);
    app.dispatch(UiAction::CancelReloadLibrary);
    assert!(!app.view.reload_confirm_open);
    assert_eq!(app.view.status_banner, conflict);
    assert_eq!(app.view.new_note_content, "unsaved note");
    assert_eq!(app.workspace_ref().papers[0].title, "Alpha");
    app.dispatch(UiAction::ReloadLibrary);
    let fx = app.dispatch(UiAction::ConfirmReloadLibrary);
    assert_eq!(fx.toast.as_deref(), Some("已从数据库重新加载最新记录"));
    assert!(!app.view.reload_confirm_open);
    assert!(app.view.new_note_content.is_empty());
    assert_eq!(app.workspace_ref().papers[0].title, "Alpha Remote");
}

/// 评论清空也是草稿，未修改的评论可直接重载。
#[test]
fn reload_checks_comment_only_when_edited() {
    let (_dir, _cfg, _lib, mut app) = seeded_app();
    let wb = &mut app.view.reader_workbench;
    wb.begin_comment_edit("comment", "existing comment");
    wb.editing_comment_draft.clear();
    assert!(!app.has_note_drafts() && !app.has_unsaved_library_changes());

    app.dispatch(UiAction::ReloadLibrary);
    assert!(app.view.reload_confirm_open);
    app.dispatch(UiAction::CancelReloadLibrary);
    let wb = &mut app.view.reader_workbench;
    assert_eq!(wb.editing_comment_id.as_deref(), Some("comment"));
    assert!(wb.editing_comment_draft.is_empty());
    wb.begin_comment_edit("comment", "existing comment");

    let fx = app.dispatch(UiAction::ReloadLibrary);
    assert_eq!(fx.toast.as_deref(), Some("已从数据库重新加载最新记录"));
    assert!(!app.view.reload_confirm_open);
}

/// 验证确认时会复查任务并保留待写盘的记录。
#[test]
fn reload_checks_pending_library_changes_and_rechecks_sync() {
    let (_dir, cfg, lib, mut app) = seeded_app();
    let mut paper = app.workspace_ref().papers[0].clone();
    mutate_externally(&cfg, &lib, paper.id.as_str(), "Alpha Remote");
    paper.title = "Alpha Local".into();
    assert!(app.persist_paper(paper).unwrap_err().contains("LITBOARD_CONFLICT"));
    assert!(app.has_unsaved_library_changes());
    assert!(!app.has_note_drafts());

    app.dispatch(UiAction::ReloadLibrary);
    assert!(app.view.reload_confirm_open);
    app.settings_rt.bg.sync_revision = Some(app.workspace_revision().unwrap());
    let fx = app.dispatch(UiAction::ConfirmReloadLibrary);
    assert!(fx.toast.unwrap().contains("进行中"));
    assert!(!app.view.reload_confirm_open);
    assert!(app.has_unsaved_library_changes());
    assert_eq!(app.workspace_ref().papers[0].title, "Alpha Local");
}

/// 验证读库失败后仍能从原冲突提示再次重载。
#[test]
fn reload_read_failure_keeps_the_draft_and_conflict_banner() {
    let (_dir, cfg, lib, mut app) = seeded_app();
    mutate_externally(&cfg, &lib, "p1", "Alpha Remote");
    app.dispatch(UiAction::ConfirmDeletePaper(PaperId::new("p1").unwrap()));
    let conflict = app.view.status_banner.clone();
    app.view.selected_row = Some(0);
    app.view.begin_inline_edit();
    app.view.edit_draft.title = "unsaved title".into();
    app.dispatch(UiAction::ReloadLibrary);
    assert!(app.view.reload_confirm_open);

    let conn = rusqlite::Connection::open(lib.join("litboard.sqlite")).unwrap();
    conn.execute("UPDATE papers SET data = 'invalid JSON' WHERE id = 'p1'", []).unwrap();
    let fx = app.dispatch(UiAction::ConfirmReloadLibrary);

    assert!(fx.toast.unwrap().contains("重新加载失败"));
    assert!(!app.view.reload_confirm_open);
    assert_eq!(app.view.status_banner, conflict);
    assert!(app.has_paper_form_edits());
    assert_eq!(app.view.edit_draft.title, "unsaved title");
    assert_eq!(app.workspace_ref().papers[0].title, "Alpha");
}
