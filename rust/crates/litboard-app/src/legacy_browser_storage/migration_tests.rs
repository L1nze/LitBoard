//! 使用隔离 SQLite 验证首启、并发重试及文献删除版本。

use super::*;
use crate::actions_library::now_millis;
#[cfg(windows)]
use crate::app_settings::{AppSettings, save_settings_atomic};
#[cfg(windows)]
use crate::data_bootstrap::write_locator_file;
use litboard_model::WorkspaceSnapshot;
#[cfg(windows)]
use litboard_ui::{LibraryScope, UiAction};
use std::fs;

const MARK: &str = "litboard.trashHiddenAt";

/// 普通软删与手动永久隐藏按键而非年龄区分。
#[cfg(windows)]
#[test]
fn first_open_imports_once_for_the_same_library() {
    let dir = tempfile::tempdir().unwrap();
    let at = now_millis();
    seed_library(dir.path(), dir.path(), at);
    let backup = crate::data_bootstrap::ensure_pre_rust_backup(dir.path()).unwrap().unwrap();
    let backup_before = Sha256::digest(fs::read(&backup).unwrap());
    let source = seed_browser(dir.path(), r#"{"purged":true,"active":true,"missing":true,"已删除测试":true}"#);
    let before = hashes(&source);
    let mut app = open(dir.path(), dir.path(), dir.path());
    let service = app.library.as_ref().unwrap();
    assert_eq!(service.get_read_position(RECEIPT).unwrap(), Some(Value::Bool(true)), "{:?}", app.view.status_banner);
    assert_marks(&app, &["purged", "已删除测试"]);
    app.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    assert_eq!(app.view.stats.trash_count, 1);
    assert_eq!(app.view.visible_papers[0].id, paper("ordinary"));
    assert_eq!(hashes(&source), before);
    assert_eq!(Sha256::digest(fs::read(&backup).unwrap()), backup_before);
    drop(app);
    change_deletion(dir.path(), dir.path(), at + 5_000);
    fs::remove_dir_all(source).unwrap();
    let reopened = open(dir.path(), dir.path(), dir.path());
    assert_marks(&reopened, &["已删除测试"]);
    assert!(!reopened.view.status_banner.as_deref().unwrap_or_default().contains("回收站标记"));
}

/// 相同文献 ID 或引用不会替代旧定位关系。
#[cfg(windows)]
#[test]
fn refuses_profile_bound_to_a_different_library() {
    let root = tempfile::tempdir().unwrap();
    let cfg = root.path().join("config");
    let library = root.path().join("library");
    let other = root.path().join("other");
    fs::create_dir_all(&cfg).unwrap();
    let at = now_millis();
    seed_library(&cfg, &library, at);
    seed_library(&cfg, &other, at);
    write_locator_file(root.path(), &cfg, &library).unwrap();
    seed_browser(&cfg, r#"["purged"]"#);
    let unrelated = open(&cfg, &other, root.path());
    assert_marks(&unrelated, &[]);
    assert!(unrelated.view.status_banner.as_deref().unwrap().contains("定位不一致"));
    let bound = open(&cfg, &library, root.path());
    assert_marks(&bound, &["purged"]);
}

/// 占用时保留现状并允许合法重开重试。
#[cfg(windows)]
#[test]
fn occupied_browser_can_retry_after_lock_release() {
    let dir = tempfile::tempdir().unwrap();
    seed_library(dir.path(), dir.path(), now_millis());
    let source = seed_browser(dir.path(), r#"["purged"]"#);
    let before = hashes(&source);
    let held = OpenOptions::new().read(true).write(true).open(source.join("LOCK")).unwrap();
    held.try_lock().unwrap();
    let blocked = open(dir.path(), dir.path(), dir.path());
    assert_marks(&blocked, &[]);
    assert!(blocked.view.status_banner.as_deref().unwrap().contains("正在使用"));
    assert_eq!(blocked.library.as_ref().unwrap().get_read_position(RECEIPT).unwrap(), None);
    drop((held, blocked));
    assert_marks(&open(dir.path(), dir.path(), dir.path()), &["purged"]);
    assert_eq!(hashes(&source), before);
}

/// 已重删的记录不会吃到冻结批次中的旧标记。
#[cfg(windows)]
#[test]
fn interrupted_migration_retries_frozen_deletion_versions() {
    let dir = tempfile::tempdir().unwrap();
    let at = now_millis();
    seed_library(dir.path(), dir.path(), at);
    let app = open(dir.path(), dir.path(), dir.path());
    let service = app.library.as_ref().unwrap();
    let saved = json!([{"id":"purged","deleted_at":at,"added_at":111},
        {"id":"已删除测试","deleted_at":at,"added_at":111}]);
    service.set_read_position(RECEIPT, &saved).unwrap();
    drop(app);
    change_deletion(dir.path(), dir.path(), at + 1);
    assert_marks(&open(dir.path(), dir.path(), dir.path()), &["已删除测试"]);
}

/// 用户选择的导出须匹配当前库，可在源缺失时使用。
#[test]
fn explicitly_selected_export_checks_target_and_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let path = dir.path().join("chosen.json");
    seed_library(dir.path(), dir.path(), now_millis());
    let mut app = open(dir.path(), dir.path(), dir.path());
    write_export(&path, other.path());
    assert!(app.import_legacy_trash_export(&path).is_err());
    assert_marks(&app, &[]);
    write_export(&path, dir.path());
    assert_eq!(app.import_legacy_trash_export(&path).unwrap(), 1);
    assert_marks(&app, &["purged"]);
    assert_eq!(app.import_legacy_trash_export(&path).unwrap(), 0);
    drop(app);
    let reopened = open(dir.path(), dir.path(), dir.path());
    assert_marks(&reopened, &["purged"]);
}

/// 文件回执跨数据库快照恢复保留。
#[test]
fn restoring_an_earlier_database_keeps_the_completion_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let at = now_millis();
    seed_library(dir.path(), dir.path(), at);
    let mut app = open(dir.path(), dir.path(), dir.path());
    let export = dir.path().join("chosen.json");
    write_export(&export, dir.path());
    assert_eq!(app.import_legacy_trash_export(&export).unwrap(), 1);
    drop(app);
    fs::copy(dir.path().join("litboard.sqlite.pre-rust.bak"), dir.path().join("litboard.sqlite")).unwrap();
    let mut restored = open(dir.path(), dir.path(), dir.path());
    assert_marks(&restored, &[]);
    assert_eq!(restored.import_legacy_trash_export(&export).unwrap(), 0);
}

/// Rust 设置优先，已有值无需重读旧源。
#[cfg(windows)]
#[test]
fn existing_rust_settings_take_precedence() {
    let dir = tempfile::tempdir().unwrap();
    seed_library(dir.path(), dir.path(), now_millis());
    crate::data_bootstrap::ensure_pre_rust_backup(dir.path()).unwrap();
    let source = seed_browser(dir.path(), "[]");
    let read = || read_ui_preferences(dir.path(), dir.path(), Some(dir.path())).unwrap();
    assert_eq!(read().unwrap().theme.as_deref(), Some("dark-nord"));
    let settings = AppSettings { theme_preset: "dark-dracula".into(), ..AppSettings::default() };
    save_settings_atomic(dir.path(), &settings).unwrap();
    fs::remove_file(source.join("CURRENT")).unwrap();
    assert_eq!(read(), None);
    let app = open(dir.path(), dir.path(), dir.path());
    assert_eq!(app.settings.theme_preset, "dark-dracula");
}

/// 首次升级迁移两项查找偏好并保持已迁移值。
#[cfg(windows)]
#[test]
fn pdf_find_preferences_survive_first_upgrade_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    seed_library(root, root, now_millis());
    let source = seed_browser(root, "[]");
    let before = hashes(&source);
    let app = open(root, root, root);
    assert!(app.settings.pdf_find_case_sensitive);
    assert!(!app.settings.pdf_find_whole_word);
    assert_eq!(app.settings.language, "en");
    assert!(root.join("settings.json").exists());
    assert_eq!(hashes(&source), before);
    drop(app);
    fs::remove_dir_all(source).unwrap();
    let app = open(root, root, root);
    assert!(app.settings.pdf_find_case_sensitive);
    assert!(!app.settings.pdf_find_whole_word);
    assert_eq!(app.settings.language, "en");
}

/// 分离目录含空写入批次时一次性迁移设置与回收站标记。
#[cfg(windows)]
#[test]
fn separated_dirs_migrate_settings_and_trash_with_empty_batches() {
    let root = tempfile::tempdir().unwrap();
    let (cfg, lib) = (root.path().join("config"), root.path().join("library"));
    fs::create_dir_all(&cfg).unwrap();
    seed_library(&cfg, &lib, now_millis());
    write_locator_file(root.path(), &cfg, &lib).unwrap();
    let source = seed_browser(&cfg, r#"["purged"]"#);
    let log_path = fs::read_dir(&source).unwrap().map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "log")).unwrap();
    let mut bytes = fs::read(&log_path).unwrap();
    append_log_record(&mut bytes, &empty_batch(6));
    append_log_record(&mut bytes, &empty_batch(6));
    append_log_record(&mut bytes, &put_batch(6, b"_file://\0\x01litboard.theme", b"\x01dark-dracula"));
    append_log_record(&mut bytes, &empty_batch(7));
    fs::write(&log_path, bytes).unwrap();
    let before = hashes(&source);
    let app = open(&cfg, &lib, root.path());
    assert_eq!(app.view.status_banner, None);
    assert_eq!(app.settings.write_block, None);
    assert_eq!(app.settings.theme_preset, "dark-dracula");
    assert!(cfg.join("settings.json").is_file());
    assert!(lib.join(COMPLETE).is_file());
    assert_marks(&app, &["purged"]);
    assert_eq!(hashes(&source), before);
}

/// 初始化四条同龄的合成记录和旧版镜像语言。
fn seed_library(config: &Path, library: &Path, at: i64) {
    fs::create_dir_all(library).unwrap();
    let mut svc = WorkspaceService::open(config, library).unwrap();
    let workspace: WorkspaceSnapshot = serde_json::from_value(json!({"papers":[
        {"id":"ordinary","title":"Ordinary","deletedAt":at,"addedAt":111},
        {"id":"purged","title":"Purged","deletedAt":at,"addedAt":111},
        {"id":"active","title":"Active","addedAt":111},
        {"id":"已删除测试","title":"Unicode","deletedAt":at,"addedAt":111},
        {"id":"expired","title":"Expired","deletedAt":at-31*86_400_000,"addedAt":111}
    ]})).unwrap();
    svc.replace_all(workspace).unwrap();
    svc.set_read_position("uiLang", &json!("en")).unwrap();
}

/// 模拟恢复后重新删除原文献。
#[cfg(windows)]
fn change_deletion(config: &Path, library: &Path, at: i64) {
    let mut svc = WorkspaceService::open(config, library).unwrap();
    let mut paper = svc.workspace().papers.iter().find(|p| p.id.as_str() == "purged").unwrap().clone();
    paper.deleted_at = None;
    svc.upsert_paper(paper.clone());
    svc.save_incremental().unwrap().into_result().unwrap();
    paper.deleted_at = Some(at);
    svc.upsert_paper(paper);
    svc.save_incremental().unwrap().into_result().unwrap();
}

/// 写用户显式选择的合成导出。
fn write_export(path: &Path, library: &Path) {
    let export = json!({"version":1,"source":"litboard/electron-v1.1.0/file://",
        "library_dir":library,"hidden_purged":["purged","active","missing"]});
    fs::write(path, serde_json::to_vec(&export).unwrap()).unwrap();
}

/// 启动只使用临时目录的文献库。
fn open(config: &Path, library: &Path, bootstrap: &Path) -> AppState {
    AppState::open_library_with_bootstrap(config, library, Some(bootstrap)).unwrap()
}

/// 核对每个文献存储的实际隐藏标记。
fn assert_marks(app: &AppState, expected: &[&str]) {
    let actual: BTreeSet<_> = app.workspace_ref().papers.iter()
        .filter(|paper| paper.source_meta.get(MARK).and_then(Value::as_i64) == paper.deleted_at && paper.deleted_at.is_some())
        .map(|paper| paper.id.as_str()).collect();
    assert_eq!(actual, expected.iter().copied().collect());
}
