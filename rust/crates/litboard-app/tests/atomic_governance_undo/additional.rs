//! 其他纯数据库批量动作和失败路径。

use super::{Fixture, assert_roundtrip, check};
use litboard_types::PaperId;
use litboard_ui::{BulkEditDraft, FolderDropMode, GovAction, UiAction};
use serde_json::json;

/// 创建含两篇共同标签、作者文献的测试库。
fn two_papers() -> Fixture {
    Fixture::new(json!({"folders":[{"id":"f","name":"Folder"}],"papers":[
        {"id":"a","title":"First","tags":["old"],"authors":["A, Alice"]},
        {"id":"b","title":"Second","tags":["old"],"authors":["A, Alice"]}
    ]}))
}

/// 验证各类批量编辑和关联操作各自生成撤销记录。
#[test]
fn each_bulk_edit_and_relationship_action_has_its_own_history() {
    let actions = [
        GovAction::BulkAddToFolder("f".into()),
        GovAction::ApplyBulkEdit(BulkEditDraft {
            rating: Some(4),
            ..Default::default()
        }),
        GovAction::MergeAuthors {
            variants: vec!["A, Alice".into()],
            canonical: "B, Alice".into(),
        },
        GovAction::MergeTags {
            sources: vec!["old".into()],
            target: "new".into(),
        },
        GovAction::DeleteTag("old".into()),
        GovAction::LinkRelatedPaper {
            source_id: PaperId::new("a").unwrap(),
            target_id: PaperId::new("b").unwrap(),
        },
    ];
    for action in actions {
        let f = two_papers();
        let before = f.snapshot();
        let mut app = f.app();
        check(&mut app, &["a", "b"]);
        app.dispatch(UiAction::Governance(action));
        assert_roundtrip(&f, &mut app, &before);
    }
}

/// 验证合成库批量加标签可一次撤销和重做。
#[test]
fn synthetic_batch_uses_one_undo_and_redo() {
    let mut app = litboard_app::AppState::with_synthetic_count(5);
    app.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    app.dispatch(UiAction::Governance(GovAction::BulkAddTag(
        "isolated-new-tag".into(),
    )));
    assert!(
        app.view
            .visible_papers
            .iter()
            .all(|p| p.tags.iter().any(|t| t == "isolated-new-tag"))
    );
    app.dispatch(UiAction::Undo);
    assert!(!app.view.can_undo && app.view.can_redo);
    assert!(
        app.view
            .visible_papers
            .iter()
            .all(|p| !p.tags.iter().any(|t| t == "isolated-new-tag"))
    );
    app.dispatch(UiAction::Redo);
    assert!(app.view.can_undo && !app.view.can_redo);
    assert!(
        app.view
            .visible_papers
            .iter()
            .all(|p| p.tags.iter().any(|t| t == "isolated-new-tag"))
    );
}

/// 验证批量恢复回收站文献仅占一次历史记录。
#[test]
fn bulk_restore_is_one_history_entry() {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    let f = Fixture::new(json!({"papers":[
        {"id":"a","title":"First","deletedAt":now-1},{"id":"b","title":"Second","deletedAt":now}
    ]}));
    let before = f.snapshot();
    let mut app = f.app();
    check(&mut app, &["a", "b"]);
    app.dispatch(UiAction::Governance(GovAction::BulkRestore));
    assert!(f.snapshot().papers.iter().all(|p| p.deleted_at.is_none()));
    assert_roundtrip(&f, &mut app, &before);
}

/// 验证跨父目录移动遇同名时拒绝且无撤销历史。
#[test]
fn cross_parent_move_rejects_duplicate_name_without_history() {
    let f = Fixture::new(json!({"folders":[
        {"id":"a","name":"A"},{"id":"b","name":"B"},
        {"id":"child_a","name":"Same","parentId":"a"},
        {"id":"child_b","name":"SAME","parentId":"b"}
    ]}));
    let before = f.snapshot();
    let mut app = f.app();
    let fx = app.dispatch(UiAction::MoveFolder {
        source_id: "child_a".into(),
        target_id: Some("b".into()),
        mode: FolderDropMode::Inside,
    });
    assert!(fx.toast.unwrap().contains("同名"));
    assert_eq!(f.snapshot(), before);
    assert!(!app.view.can_undo && !app.view.can_redo);
}

/// 验证保存失败保留整个批量动作以便重试和撤销。
#[test]
fn injected_save_error_keeps_entire_group_for_retry_and_undo() {
    let f = two_papers();
    let before = f.snapshot();
    let mut app = f.app();
    let db = rusqlite::Connection::open(f.0.path().join("litboard.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail BEFORE UPDATE ON papers BEGIN SELECT RAISE(ABORT,'injected'); END",
    )
    .unwrap();
    check(&mut app, &["a", "b"]);
    let fx = app.dispatch(UiAction::Governance(GovAction::BulkAddTag("new".into())));
    assert!(fx.toast.unwrap().contains("保存失败"));
    assert!(app.has_unsaved_library_changes() && app.view.can_undo);
    assert_eq!(f.snapshot(), before);
    db.execute_batch("DROP TRIGGER fail").unwrap();
    app.retry_library_save().unwrap();
    assert_roundtrip(&f, &mut app, &before);
}

/// 验证撤销冲突保留远端编辑且只有一条重做记录。
#[test]
fn conflicting_undo_retains_remote_change_and_one_redo_entry() {
    let f = two_papers();
    let before = f.snapshot();
    let mut app = f.app();
    check(&mut app, &["a", "b"]);
    app.dispatch(UiAction::Governance(GovAction::BulkAddTag("new".into())));
    let mut remote = f.service();
    let mut p = remote.workspace().papers[0].clone();
    p.title = "remote edit".into();
    remote.upsert_paper(p);
    remote.save_incremental().unwrap().into_result().unwrap();
    let fx = app.dispatch(UiAction::Undo);
    assert!(fx.toast.unwrap().contains("冲突"));
    assert!(app.has_unsaved_library_changes());
    assert!(!app.view.can_undo && app.view.can_redo);
    let reopened = f.snapshot();
    assert_eq!(reopened.papers[0].title, "remote edit");
    assert_eq!(reopened.papers[1], before.papers[1]);
}
