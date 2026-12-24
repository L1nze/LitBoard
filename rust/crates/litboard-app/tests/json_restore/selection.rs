//! JSON 分流、独立确认与取消。

use super::support::{TestLibrary, assert_original};
use litboard_ui::UiAction;

/// 验证备份与普通文件混选时无论顺序均不写库。
#[test]
fn mixed_backup_batch_never_writes_in_either_order() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let backup = tmp.backup();
    let csl = tmp.csl();
    let bib = tmp.file("ordinary.bib", "@article{a,title={Additional article}}");
    let pdf = tmp.pdf("ordinary.pdf", "Additional research paper");
    for ordinary in [csl, bib, pdf] {
        for paths in [[ordinary.clone(), backup.clone()], [backup.clone(), ordinary]] {
            let mut app = tmp.open();
            let message = app.import_local_files(&paths);
            assert_original(&app);
            assert!(message.contains("单独"), "{message}");
            assert!(app.view.restore_json_prompt.is_none());
            drop(app);
            assert_original(&tmp.open());
        }
    }
}

/// 验证单独选择备份仍需确认，取消后不可恢复。
#[test]
fn single_backup_does_not_replace_without_confirmation() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let mut app = tmp.open();
    app.import_local_files(&[tmp.backup()]);
    assert!(app.view.restore_json_prompt.is_some());
    assert_original(&app);
    app.dispatch(UiAction::CancelJsonRestore);
    assert!(app.view.restore_json_prompt.is_none());
    app.dispatch(UiAction::ConfirmJsonRestore);
    assert_original(&app);
    assert!(!tmp.0.join("lib/restore-backups").exists());
    drop(app);
    assert_original(&tmp.open());
}

/// 验证无效JSON报错且合法CSL数组追加文献。
#[test]
fn invalid_json_has_an_error_and_csl_array_appends() {
    let tmp = TestLibrary::new();
    tmp.seed();
    let mut app = tmp.open();
    let invalid = tmp.file("invalid.json", "{");
    let bad_backup = tmp.file("bad_backup.json", r#"{"papers":"wrong type"}"#);
    let unrelated = tmp.file("unrelated.json", r#"{"value":42}"#);
    let invalid_items = tmp.file("invalid_items.json", r#"[123, {"papers":[]}]"#);
    for path in [invalid, bad_backup, unrelated, invalid_items] {
        let msg = app.import_local_files(&[path]);
        assert!(msg.contains("失败"), "{msg}");
        assert_original(&app);
    }
    let msg = app.import_local_files(&[tmp.csl()]);
    assert!(msg.contains("新增 1"), "{msg}");
    drop(app);
    let app = tmp.open();
    assert_eq!(app.view.visible_papers.len(), 2);
    assert!(app.view.visible_papers.iter().any(|p| p.id.as_str() == "original"));
}

/// 验证空文献库和空备份同样需要恢复确认。
#[test]
fn empty_library_and_empty_backup_also_require_confirmation() {
    let tmp = TestLibrary::new();
    let mut app = tmp.open();
    app.import_local_files(&[tmp.backup()]);
    assert!(app.view.visible_papers.is_empty());
    assert!(app.view.restore_json_prompt.is_some());
    app.dispatch(UiAction::ConfirmJsonRestore);
    assert_eq!(app.view.visible_papers.len(), 1);
    let empty = tmp.file("empty.json", r#"{"papers":[]}"#);
    app.import_local_files(&[empty]);
    assert_eq!(app.view.visible_papers.len(), 1);
    app.dispatch(UiAction::ConfirmJsonRestore);
    assert!(app.view.visible_papers.is_empty());
    drop(app);
    assert!(tmp.open().view.visible_papers.is_empty());
}
