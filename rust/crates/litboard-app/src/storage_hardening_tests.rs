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
