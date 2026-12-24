//! 恢复提交、安全备份、保存失败及并发保护。

use super::support::{TestLibrary, assert_original};
use litboard_app::AppState;
use litboard_model::WorkspaceSnapshot;
use litboard_ui::UiAction;
use rusqlite::Connection;
use std::fs;

/// 验证确认恢复使用预览快照并保存原库安全备份。
#[test]
fn confirmed_restore_replaces_persisted_workspace_and_saves_safety_backup() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let mut app = tmp.open();
    seed_folder_and_note(&mut app);
    let before = tmp.reopen_service().workspace().clone();
    let path = tmp.backup();
    app.import_local_files(std::slice::from_ref(&path));
    assert_original(&app);
    // 确认只使用用户已预览的快照。
    fs::write(path, r#"{"papers":[]}"#).unwrap();
    let fx = app.dispatch(UiAction::ConfirmJsonRestore);
    assert!(fx.toast.unwrap().contains("已从 JSON 备份恢复 1"));
    assert!(app.view.restore_json_prompt.is_none());
    assert_eq!(app.view.visible_papers[0].id.as_str(), "restored");
    assert!(!app.view.can_undo && !app.view.can_redo);
    drop(app);
    assert_restored_workspace_and_backup(&tmp, &before);
}

/// 为恢复前的文献库新建文件夹及关联笔记。
fn seed_folder_and_note(app: &mut AppState) {
    app.dispatch(UiAction::CreateFolder {
        name: "Original folder".into(),
        parent_id: String::new(),
    });
    let old_id = app.view.visible_papers[0].id.clone();
    app.dispatch(UiAction::CreateNote {
        paper_id: old_id,
        title: "Original note".into(),
        content: "Original content".into(),
    });
}

/// 重开核对恢复结果并用安全备份还原旧库快照。
fn assert_restored_workspace_and_backup(tmp: &TestLibrary, before: &WorkspaceSnapshot) {
    let mut svc = tmp.reopen_service();
    assert_eq!(svc.workspace().papers[0].id.as_str(), "restored");
    assert!(svc.workspace().folders.is_empty() && svc.workspace().notes.is_empty());
    let root = tmp.0.join("lib/restore-backups");
    let backups = svc.list_backups(&root).unwrap();
    assert_eq!(backups.len(), 1);
    svc.restore_backup(&root, &backups[0].snapshot_id).unwrap();
    assert_eq!(svc.workspace(), before);
}

/// 验证恢复确认期间本地或外部修改均阻止替换。
#[test]
fn local_or_external_change_during_confirmation_blocks_restore() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let mut app = tmp.open();
    let id = app.view.visible_papers[0].id.clone();
    app.import_local_files(&[tmp.backup()]);
    app.dispatch(UiAction::SetPaperRating(id, 4));
    assert_changed_restore(&mut app);
    app.import_local_files(&[tmp.backup()]);
    let mut other = tmp.reopen_service();
    let mut paper = other.workspace().papers[0].clone();
    paper.title = "Remote edit".into();
    other.upsert_paper(paper);
    other.save_incremental().unwrap().into_result().unwrap();
    assert_changed_restore(&mut app);
    // 再次选择备份也不能使用过期基线覆盖其他连接的提交。
    app.import_local_files(&[tmp.backup()]);
    assert_changed_restore(&mut app);
    drop(other);
    drop(app);
    let reopened = tmp.open();
    assert_original(&reopened);
    assert_eq!(reopened.view.visible_papers[0].title, "Remote edit");
}

/// 提交恢复确认并核对库变化提示及原文献保留。
fn assert_changed_restore(app: &mut AppState) {
    let fx = app.dispatch(UiAction::ConfirmJsonRestore);
    assert!(fx.toast.unwrap().contains("已变化"));
    assert_original(app);
}

/// 验证未保存编辑阻止恢复且事务失败保留旧库。
#[test]
fn dirty_changes_and_transaction_failure_preserve_original() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let db = Connection::open(tmp.0.join("lib/litboard.sqlite")).unwrap();
    let mut app = tmp.open();
    assert_dirty_changes_block_restore(&mut app, &tmp, &db);
    db.execute_batch("DROP TRIGGER fail_edit").unwrap();
    app.retry_library_save().unwrap();
    assert_failed_restore_retains_original(&mut app, &tmp, &db);
    drop(app);
    assert_original(&tmp.open());
}

/// 注入编辑保存故障并核对未保存状态阻止恢复。
fn assert_dirty_changes_block_restore(app: &mut AppState, tmp: &TestLibrary, db: &Connection) {
    let id = app.view.visible_papers[0].id.clone();
    db.execute_batch(
        "CREATE TRIGGER fail_edit BEFORE UPDATE ON papers
         BEGIN SELECT RAISE(ABORT,'injected edit failure'); END"
    ).unwrap();
    let fx = app.dispatch(UiAction::SetPaperRating(id, 5));
    assert!(fx.toast.unwrap().contains("失败"));
    assert!(app.has_unsaved_library_changes());
    let msg = app.import_local_files(&[tmp.backup()]);
    assert!(msg.contains("未保存"), "{msg}");
    assert!(app.view.restore_json_prompt.is_none());
    assert!(app.has_unsaved_library_changes());
}

/// 注入恢复事务故障并核对原库保留且无未保存编辑。
fn assert_failed_restore_retains_original(app: &mut AppState, tmp: &TestLibrary, db: &Connection) {
    db.execute_batch(
        "CREATE TRIGGER fail_restore BEFORE INSERT ON papers WHEN NEW.id = 'restored'
         BEGIN SELECT RAISE(ABORT,'injected restore failure'); END"
    ).unwrap();
    app.import_local_files(&[tmp.backup()]);
    assert!(app.view.restore_json_prompt.is_some());
    let fx = app.dispatch(UiAction::ConfirmJsonRestore);
    let msg = fx.toast.unwrap();
    assert!(msg.contains("injected restore failure"), "{msg}");
    assert_original(app);
    assert!(!app.has_unsaved_library_changes());
}

/// 界面预检与事务开始之间发生写入。
#[test]
fn guarded_replacement_rejects_concurrent_commit() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let mut local = tmp.reopen_service();
    let version = local.data_version().unwrap();
    let mut other = tmp.reopen_service();
    let mut paper = other.workspace().papers[0].clone();
    paper.title = "Concurrent committed edit".into();
    other.upsert_paper(paper);
    other.save_incremental().unwrap().into_result().unwrap();
    let next = serde_json::from_str(r#"{"papers":[]}"#).unwrap();
    let err = local.replace_all_if_unchanged(next, version).unwrap_err();
    assert!(err.to_string().contains("已变化"));
    assert_eq!(local.workspace().papers[0].id.as_str(), "original");
    assert_eq!(tmp.reopen_service().workspace().papers[0].title, "Concurrent committed edit");
}

/// 验证安全备份无法写入时拒绝替换原库。
#[test]
fn unavailable_safety_backup_prevents_replacement() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let mut app = tmp.open();
    fs::write(tmp.0.join("lib/restore-backups"), "blocked backup directory").unwrap();
    app.import_local_files(&[tmp.backup()]);
    let fx = app.dispatch(UiAction::ConfirmJsonRestore);
    assert!(fx.toast.unwrap().contains("安全备份失败"));
    assert_original(&app);
    drop(app);
    assert_original(&tmp.open());
}
