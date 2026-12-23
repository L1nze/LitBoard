//! 应用启动、索引迁移和退出守卫的跨模块回归测试。
#![forbid(unsafe_code)]

#[allow(dead_code)]
mod common;

use common::unique_temp_dir;
use cpui::{App, Window};
use litboard_app::{AppState, LitBoardApp};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_search::FulltextStore;
use litboard_ui::{SettingsAction, UiAction};
use rusqlite::Connection;
use std::fs;
use std::path::Path;

/// 旧库导入成功后仍能看到设置迁移失败提示。
#[test]
fn startup_reports_migration_error_after_import() {
    let root = unique_temp_dir("lb-startup");
    fs::write(root.join("library.v1.json"), r#"[{"id":"p","title":"legacy"}]"#).unwrap();
    fs::write(root.join("integrations.json"), "{}").unwrap();
    fs::create_dir(root.join("settings.json")).unwrap();
    let app = AppState::open_library(&root, &root).unwrap();
    assert_eq!(app.view.visible_papers[0].title, "legacy");
    assert!(app.view.status_banner.as_deref().unwrap().contains("迁移失败"));
    drop(app);
    fs::remove_dir_all(root).unwrap();
}

/// 旧版搜索入口同步高亮，远页缩略图延迟加载。
#[test]
fn legacy_reader_search_updates_find_state() {
    let root = unique_temp_dir("lb-reader-search");
    let file = root.join("paper.pdf");
    let page = SamplePageSpec::new(400.0, 300.0, &["LitBoard search"]);
    fs::write(&file, build_sample_pdf("paper", &vec![page; 10], &[])).unwrap();
    let mut app = AppState::open_library(&root, &root).unwrap();
    app.import_local_files(&[file]);
    let id = app.view.visible_papers[0].id.clone();
    app.dispatch(UiAction::OpenPaperReader(id));
    let tab = app.view.active_tab_id.clone().unwrap();
    assert!(app.view.reader_workbench.sidebar_thumbs[&tab][9].bitmap.is_none());
    app.dispatch(UiAction::ReaderSearch(tab, "search".into()));
    assert_eq!(app.view.reader_workbench.find_state.total_hits, 10);
    assert_eq!(app.view.reader_tabs[0].search_hit_rects.len(), 1);
    drop(app);
    fs::remove_dir_all(root).unwrap();
}

/// 用独立连接核对主库中的索引行数。
fn index_count(dir: &Path) -> i64 {
    FulltextStore::open_library(dir).unwrap().stats().unwrap().entries
}

/// 搬移后清理与重建索引均应写入新库。
#[test]
fn index_follows_library_move_and_reopen() {
    let root = unique_temp_dir("lb-move-index");
    let (cfg, lib, next) = (root.join("cfg"), root.join("lib"), root.join("next"));
    let file = root.join("paper.pdf");
    let page = SamplePageSpec::new(400.0, 300.0, &["LitBoard search"]);
    fs::write(&file, build_sample_pdf("paper", &[page], &[])).unwrap();
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    app.import_local_files(&[file]);
    app.dispatch(UiAction::Settings(SettingsAction::ClearFulltextIndex));
    drop(app);
    assert_eq!(index_count(&lib), 0);
    let mut app = AppState::open_library(&cfg, &lib).unwrap();
    app.dispatch(UiAction::Settings(SettingsAction::BuildFulltextIndex));
    app.wait_for_background_jobs(std::time::Duration::from_secs(10));
    assert_eq!(index_count(&lib), 1);
    app.view.settings.library_dir = next.to_string_lossy().into_owned();
    app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    assert_eq!(index_count(&next), 1);
    app.dispatch(UiAction::Settings(SettingsAction::ClearFulltextIndex));
    assert_eq!(index_count(&next), 0);
    app.dispatch(UiAction::Settings(SettingsAction::BuildFulltextIndex));
    app.wait_for_background_jobs(std::time::Duration::from_secs(10));
    assert_eq!(index_count(&next), 1);
    drop(app);
    let mut reopened = AppState::open_library(&cfg, &next).unwrap();
    reopened.dispatch(UiAction::Settings(SettingsAction::ClearFulltextIndex));
    assert_eq!(index_count(&next), 0);
    drop(reopened);
    fs::remove_dir_all(root).unwrap();
}

/// 即使窗口脏标记重置，未提交写入仍阻止退出。
#[test]
fn close_guard_checks_pending_sqlite_changes() {
    let root = unique_temp_dir("lb-close");
    fs::write(root.join("library.v1.json"), r#"[{"id":"p","title":"paper"}]"#).unwrap();
    let mut app = LitBoardApp::open_library(&root, &root).unwrap();
    let db = Connection::open(root.join("litboard.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER fail BEFORE UPDATE ON papers BEGIN SELECT RAISE(ABORT,'injected'); END").unwrap();
    let id = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::SetPaperRating(id, 4));
    assert!(app.state.has_unsaved_library_changes());
    app.state.lifecycle.dirty = false;
    assert!(!app.close_requested(Window::named("main")));
    assert!(app.state.view.close_confirm_open);
    app.state.dispatch(UiAction::CancelQuit);
    db.execute_batch("DROP TRIGGER fail").unwrap();
    app.state.retry_library_save().unwrap();
    assert!(app.close_requested(Window::named("main")));
    drop((db, app));
    fs::remove_dir_all(root).unwrap();
}
