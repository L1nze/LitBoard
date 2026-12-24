//! 阅读时间不参与内容冲突、撤销与重做的隔离校验。

use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use std::path::Path;
#[path = "support/reading_library.rs"]
mod reading_library;
use reading_library::Temp;

/// 初始化含未记录阅读时间的合成题录库。
fn seed(path: &Path) -> WorkspaceService {
    let mut svc = WorkspaceService::open(path, path).unwrap();
    let p: PaperSnapshot = serde_json::from_str(r#"{"id":"p","title":"Initial","lastReadAt":null}"#).unwrap();
    svc.upsert_paper(p);
    svc.save_incremental().unwrap().into_result().unwrap();
    svc
}

/// 阅读时间更新不提交未保存的内容，也不吞掉跨连接内容冲突。
#[test]
fn reading_during_stale_edit_keeps_conflict_and_draft() {
    let tmp = Temp::new();
    let mut a = seed(&tmp.0);
    let mut b = WorkspaceService::open(&tmp.0, &tmp.0).unwrap();
    let mut remote = b.workspace().papers[0].clone();
    remote.title = "Remote title".into();
    b.upsert_paper(remote);
    b.save_incremental().unwrap().into_result().unwrap();
    let mut local = a.workspace().papers[0].clone();
    local.title = "Local draft".into();
    a.upsert_paper(local);
    let history = a.history_flags();
    assert!(a.record_read_at("p", 1234).unwrap());
    assert!(a.has_unsaved_changes());
    assert_eq!(a.history_flags(), history);
    assert_eq!(a.workspace().papers[0].title, "Local draft");
    let reopened = WorkspaceService::open(&tmp.0, &tmp.0).unwrap();
    assert_eq!(reopened.workspace().papers[0].title, "Remote title");
    assert_eq!(reopened.workspace().papers[0].last_read_at, Some(1234));
    assert!(a.save_incremental().unwrap().into_result().is_err());
}

/// 时间更新单独持久化，正常内容保存及撤销均不降低时间。
#[test]
fn reading_does_not_create_history_or_rollback_time() {
    let tmp = Temp::new();
    drop(seed(&tmp.0));
    let mut a = WorkspaceService::open(&tmp.0, &tmp.0).unwrap();
    let mut b = WorkspaceService::open(&tmp.0, &tmp.0).unwrap();
    assert!(b.record_read_at("p", 2000).unwrap());
    assert!(!b.has_unsaved_changes() && !b.history_flags().0);
    let mut edited = a.workspace().papers[0].clone();
    edited.title = "Edited".into();
    a.upsert_paper(edited);
    assert!(a.record_read_at("p", 1000).unwrap());
    a.save_incremental().unwrap().into_result().unwrap();
    assert_eq!(WorkspaceService::open(&tmp.0, &tmp.0).unwrap().workspace().papers[0].last_read_at, Some(2000));
    assert!(a.record_read_at("p", 3000).unwrap());
    assert!(a.undo());
    assert_eq!(a.workspace().papers[0].title, "Initial");
    assert_eq!(a.workspace().papers[0].last_read_at, Some(3000));
    a.save_incremental().unwrap().into_result().unwrap();
    assert!(a.redo());
    assert_eq!(a.workspace().papers[0].last_read_at, Some(3000));
    a.save_incremental().unwrap().into_result().unwrap();
    let reopened = WorkspaceService::open(&tmp.0, &tmp.0).unwrap();
    assert_eq!(reopened.workspace().papers[0].title, "Edited");
    assert_eq!(reopened.workspace().papers[0].last_read_at, Some(3000));
}

/// 多次修改同一文献只保留动作开始前的版本，阅读时间独立前进。
#[test]
fn grouped_undo_preserves_read_time_and_does_not_consume_empty_group() {
    let tmp = Temp::new();
    drop(seed(&tmp.0));
    let mut svc = WorkspaceService::open(&tmp.0, &tmp.0).unwrap();
    svc.begin_history_group();
    for title in ["Intermediate", "Final"] {
        let mut paper = svc.workspace().papers[0].clone();
        paper.title = title.into();
        svc.upsert_paper(paper);
    }
    svc.finish_history_group("bulk");
    svc.save_incremental().unwrap().into_result().unwrap();
    assert!(svc.record_read_at("p", 2000).unwrap());
    assert!(svc.undo());
    assert_eq!(svc.workspace().papers[0].title, "Initial");
    assert_eq!(svc.workspace().papers[0].last_read_at, Some(2000));
    svc.save_incremental().unwrap().into_result().unwrap();
    svc.begin_history_group();
    svc.finish_history_group("empty");
    assert_eq!(svc.history_flags(), (false, true));
    assert!(svc.redo());
    assert_eq!(svc.workspace().papers[0].title, "Final");
    assert_eq!(svc.workspace().papers[0].last_read_at, Some(2000));
    svc.save_incremental().unwrap().into_result().unwrap();
    assert_eq!(WorkspaceService::open(&tmp.0, &tmp.0).unwrap().workspace(), svc.workspace());
}
