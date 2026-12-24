//! 已提交的文献活动状态、跨连接冲突和历史维护回执。

use litboard_library::{PaperChanges, WorkspaceService};
use litboard_model::PaperSnapshot;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct Fixture(PathBuf);

impl Fixture {
    /// 每次测试使用独立的临时 SQLite 库。
    fn new() -> Self {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("lb-paper-changes-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    /// 消费启动全量检查，随后只检查增量回执。
    fn open(&self) -> WorkspaceService {
        let mut service = WorkspaceService::open(&self.0, &self.0).unwrap();
        assert!(matches!(service.take_paper_changes(), PaperChanges::Initial));
        service
    }
}

impl Drop for Fixture {
    /// 释放文献变更测试夹具时删除临时目录。
    fn drop(&mut self) { std::fs::remove_dir_all(&self.0).unwrap(); }
}

/// 构造合成题录，可独立控制其回收站状态。
fn paper(id: &str, deleted: bool) -> PaperSnapshot {
    serde_json::from_value(json!({
        "id": id, "title": format!("Title {id}"), "key": id,
        "deletedAt": deleted.then_some(1), "addedAt": 1, "updatedAt": 1
    })).unwrap()
}

/// 取出当前文献副本用于模拟编辑或恢复。
fn find(service: &WorkspaceService, id: &str) -> PaperSnapshot {
    service.workspace().papers.iter().find(|p| p.id.as_str() == id).unwrap().clone()
}

/// 恢复回收站文献，维持现有撤销补丁入口。
fn restore(service: &mut WorkspaceService, id: &str) {
    let mut p = find(service, id);
    p.deleted_at = None;
    service.upsert_paper(p);
}

/// 保存并返回已成功写入行的活动状态。
fn save(service: &mut WorkspaceService) -> BTreeMap<String, bool> {
    service.save_incremental().unwrap().into_result().unwrap().saved_papers.into_iter().collect()
}

/// 仅比较增量待办，防止意外触发整库检查。
fn assert_changes(service: &mut WorkspaceService, expected: &[(&str, bool)]) {
    let PaperChanges::Saved(ids) = service.take_paper_changes() else { panic!("unexpected initial scan") };
    assert_eq!(ids, expected.iter().map(|(id, flag)| (id.to_string(), *flag)).collect());
}

/// 新建回收站条目、普通编辑和恢复分别产生正确登记标记。
#[test]
fn only_committed_activation_requests_registration() {
    let root = Fixture::new();
    let mut service = root.open();
    service.upsert_paper(paper("trash", true));
    service.upsert_paper(paper("active", false));
    assert!(!service.has_paper_changes());
    assert_eq!(save(&mut service), [("trash".into(), false), ("active".into(), true)].into());
    assert_changes(&mut service, &[("trash", false), ("active", true)]);

    let mut edited = find(&service, "active");
    edited.rating = 3;
    service.upsert_paper(edited);
    assert!(!service.has_paper_changes());
    assert_eq!(save(&mut service), [("active".into(), false)].into());
    assert_changes(&mut service, &[("active", false)]);

    restore(&mut service, "trash");
    assert!(!service.has_paper_changes());
    assert_eq!(save(&mut service), [("trash".into(), true)].into());
    assert_changes(&mut service, &[("trash", true)]);
    assert!(service.undo());
    assert_eq!(save(&mut service), [("trash".into(), false)].into());
    assert_changes(&mut service, &[("trash", false)]);
    assert!(service.redo());
    assert_eq!(save(&mut service), [("trash".into(), true)].into());
    assert_changes(&mut service, &[("trash", true)]);
}

/// 撤销未落盘的恢复不触发登记，撤销新建则清除待办。
#[test]
fn undo_unsaved_restore_and_redo_committed_creation() {
    let root = Fixture::new();
    let mut service = root.open();
    service.upsert_paper(paper("trash", true));
    save(&mut service);
    service.take_paper_changes();
    restore(&mut service, "trash");
    assert!(service.undo());
    assert!(save(&mut service).is_empty());
    assert_changes(&mut service, &[]);

    service.upsert_paper(paper("new", false));
    save(&mut service);
    assert!(service.undo());
    save(&mut service);
    assert_changes(&mut service, &[]);
    assert!(service.redo());
    assert_eq!(save(&mut service), [("new".into(), true)].into());
    assert_changes(&mut service, &[("new", true)]);
}

/// 修改回收站题录后保存，模拟另一连接抢先更新。
fn edit_trash(service: &mut WorkspaceService, id: &str) {
    let mut p = find(service, id);
    p.title.push_str(" external edit");
    service.upsert_paper(p);
    assert_eq!(save(service), [(id.to_owned(), false)].into());
}

/// 冲突恢复保持待保存，只有已提交的恢复进入维护队列。
#[test]
fn partial_conflict_receipt_reports_only_written_papers() {
    let root = Fixture::new();
    let mut a = root.open();
    for id in ["conflict", "restored"] { a.upsert_paper(paper(id, true)); }
    a.upsert_paper(paper("edited", false));
    save(&mut a);
    a.take_paper_changes();
    let mut b = root.open();
    edit_trash(&mut b, "conflict");
    restore(&mut a, "conflict");
    restore(&mut a, "restored");
    let mut edited = find(&a, "edited");
    edited.rating = 3;
    a.upsert_paper(edited);
    let receipt = a.save_incremental().unwrap();
    assert_eq!(receipt.conflicts.len(), 1);
    assert_eq!(receipt.conflicts[0].id, "conflict");
    assert_eq!(receipt.saved_papers.into_iter().collect::<BTreeMap<_, _>>(),
        [("restored".into(), true), ("edited".into(), false)].into());
    assert_changes(&mut a, &[("restored", true), ("edited", false)]);
    assert!(a.has_unsaved_changes());
    assert!(a.save_incremental().unwrap().saved_papers.is_empty());
    assert_changes(&mut a, &[]);
    let disk = root.open();
    assert!(find(&disk, "conflict").deleted_at.is_some());
    assert!(find(&disk, "restored").deleted_at.is_none());
}

/// 相同恢复已由另一个连接提交时，跳过的写入不重复登记。
#[test]
fn matching_external_restore_does_not_register_again() {
    let root = Fixture::new();
    let mut a = root.open();
    a.upsert_paper(paper("trash", true));
    save(&mut a);
    a.take_paper_changes();
    let mut b = root.open();
    restore(&mut b, "trash");
    assert_eq!(save(&mut b), [("trash".into(), true)].into());
    restore(&mut a, "trash");
    assert!(save(&mut a).is_empty());
    assert_changes(&mut a, &[]);
}

/// 受校验的同 ID 替换应区分恢复、编辑、新增及删除。
#[test]
fn checked_replacement_marks_reactivated_papers() {
    let root = Fixture::new();
    let mut service = root.open();
    service.upsert_paper(paper("trash", true));
    service.upsert_paper(paper("edited", false));
    service.upsert_paper(paper("unchanged", false));
    save(&mut service);
    service.take_paper_changes();
    service.upsert_paper(paper("removed", false));
    save(&mut service);
    let mut next = service.workspace().clone();
    next.papers.retain(|p| p.id.as_str() != "removed");
    for p in &mut next.papers {
        if p.id.as_str() == "trash" { p.deleted_at = None; }
        if p.id.as_str() == "edited" { p.rating = 2; }
    }
    next.papers.extend([paper("new", false), paper("new-trash", true)]);
    let version = service.data_version().unwrap();
    service.replace_all_if_unchanged(next, version).unwrap();
    assert_changes(&mut service, &[("trash", true), ("edited", false), ("new", true), ("new-trash", false)]);
    restore(&mut service, "new-trash");
    assert_eq!(save(&mut service), [("new-trash".into(), true)].into());
    assert_changes(&mut service, &[("new-trash", true)]);
}

/// 替换失败不能提前登记尚未落盘的恢复。
#[test]
fn stale_checked_replacement_does_not_enqueue() {
    let root = Fixture::new();
    let mut a = root.open();
    a.upsert_paper(paper("trash", true));
    save(&mut a);
    a.take_paper_changes();
    let mut next = a.workspace().clone();
    next.papers[0].deleted_at = None;
    let version = a.data_version().unwrap();
    let mut b = root.open();
    edit_trash(&mut b, "trash");
    assert!(a.replace_all_if_unchanged(next, version).is_err());
    assert_changes(&mut a, &[]);
    assert!(find(&root.open(), "trash").deleted_at.is_some());
}

/// 批量导入走全量差异保存，仍仅登记真实激活的文献。
#[test]
fn full_dirty_save_reports_reactivation() {
    let root = Fixture::new();
    let mut service = root.open();
    service.upsert_paper(paper("trash", true));
    service.upsert_paper(paper("edited", false));
    save(&mut service);
    service.take_paper_changes();
    let mut next = service.workspace().clone();
    for p in &mut next.papers {
        if p.id.as_str() == "trash" { p.deleted_at = None; }
        if p.id.as_str() == "edited" { p.rating = 2; }
    }
    next.papers.extend([paper("new", false), paper("new-trash", true)]);
    let raw = serde_json::to_string(&next).unwrap();
    assert!(service.import_json_text(&raw).unwrap().replaced_workspace);
    assert_changes(&mut service, &[]);
    let expected = [("trash", true), ("edited", false), ("new", true), ("new-trash", false)];
    assert_eq!(save(&mut service), expected.iter().map(|(id, flag)| (id.to_string(), *flag)).collect());
    assert_changes(&mut service, &expected);
}
