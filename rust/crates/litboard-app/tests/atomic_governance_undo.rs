//! 纯数据库治理动作的一次撤销、重做和跨连接保存保护。

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_types::PaperId;
use litboard_ui::{GovAction, UiAction};

#[path = "atomic_governance_undo/additional.rs"]
mod additional;
use serde_json::{Value, json};
use tempfile::TempDir;

struct Fixture(TempDir);

impl Fixture {
    /// 用给定快照初始化隔离治理测试库。
    fn new(value: Value) -> Self {
        let f = Self(tempfile::tempdir().unwrap());
        f.service()
            .replace_all(serde_json::from_value(value).unwrap())
            .unwrap();
        f
    }

    /// 打开隔离库的独立持久化服务连接。
    fn service(&self) -> WorkspaceService {
        WorkspaceService::open(self.0.path(), self.0.path()).unwrap()
    }

    /// 从隔离库创建应用状态。
    fn app(&self) -> AppState {
        AppState::open_library(self.0.path(), self.0.path()).unwrap()
    }

    /// 经新连接读取已持久化的工作区快照。
    fn snapshot(&self) -> WorkspaceSnapshot {
        self.service().workspace().clone()
    }
}

/// 逐个勾选指定文献用于治理操作。
fn check(app: &mut AppState, ids: &[&str]) {
    for id in ids {
        app.dispatch(UiAction::Governance(GovAction::ToggleCheckPaper(
            PaperId::new(*id).unwrap(),
        )));
    }
}

/// 一次撤销与重做均通过新的 SQLite 连接验证完整快照。
fn assert_roundtrip(f: &Fixture, app: &mut AppState, before: &WorkspaceSnapshot) {
    let after = f.snapshot();
    assert_ne!(&after, before);
    app.dispatch(UiAction::Undo);
    assert_eq!(&f.snapshot(), before);
    assert!(!app.view.can_undo && app.view.can_redo);
    app.dispatch(UiAction::Redo);
    assert_eq!(f.snapshot(), after);
    assert!(app.view.can_undo && !app.view.can_redo);
    let reopened = f.app();
    assert!(!reopened.view.can_undo && !reopened.view.can_redo);
}

/// 验证删除文件夹子树及成员归属可一次撤销重做。
#[test]
fn folder_subtree_and_members_are_one_undo() {
    let f = Fixture::new(json!({"folders":[
        {"id":"a","name":"A"},{"id":"b","name":"B","parentId":"a"},
        {"id":"c","name":"C","parentId":"b"},{"id":"keep","name":"Keep"}
    ],"papers":[
        {"id":"p1","title":"First","folderIds":["a","b","c","keep"],"notes":"note"},
        {"id":"p2","title":"Second","folderIds":["b","c"],"deletedAt":5}
    ]}));
    let before = f.snapshot();
    let mut app = f.app();
    app.dispatch(UiAction::DeleteFolder("a".into()));
    let after = f.snapshot();
    assert_eq!(after.papers[0].folder_ids, ["keep"]);
    assert_eq!(after.notes, before.notes);
    assert_roundtrip(&f, &mut app, &before);
}

/// 验证超历史容量的批量动作仍各占一次撤销记录。
#[test]
fn bulk_history_is_one_step_even_above_capacity_and_keeps_actions_separate() {
    let papers: Vec<_> = (0..60)
        .map(|n| json!({"id":format!("p{n:02}"),"title":format!("Paper {n}")}))
        .collect();
    let f = Fixture::new(json!({"papers":papers}));
    let before = f.snapshot();
    let mut app = f.app();
    app.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    app.dispatch(UiAction::Governance(GovAction::BulkAddTag("one".into())));
    let tagged = f.snapshot();
    assert!(tagged.papers.iter().all(|p| p.tags == ["one"]));
    app.dispatch(UiAction::Governance(GovAction::BulkSoftDelete));
    let deleted = f.snapshot();
    assert!(deleted.papers.iter().all(|p| p.deleted_at.is_some()));
    app.dispatch(UiAction::Undo);
    assert_eq!(f.snapshot(), tagged);
    app.dispatch(UiAction::Undo);
    assert_eq!(f.snapshot(), before);
    assert!(!app.view.can_undo);
    app.dispatch(UiAction::Redo);
    assert_eq!(f.snapshot(), tagged);
    app.dispatch(UiAction::Redo);
    assert_eq!(f.snapshot(), deleted);
}

/// 构造含重复文献、笔记及关联链接的合并测试库。
fn merge_fixture() -> Fixture {
    Fixture::new(json!({"papers":[
        {"id":"a","title":"Main","doi":"10.1234/a","tags":["one"],"relatedIds":["b"]},
        {"id":"b","title":"Duplicate","doi":"10.1234/a","tags":["two"],"relatedIds":["c"],
         "attachments":[{"id":"att","kind":"pdf","path":"isolated.pdf"}]},
        {"id":"c","title":"Related","relatedIds":["b"]},
        {"id":"d","title":"Another","doi":"10.1234/d"},
        {"id":"e","title":"Another copy","doi":"10.1234/d"}
    ],"notes":[{"id":"n1","paperId":"a","content":"first","createdAt":1,"updatedAt":1},
        {"id":"n2","paperId":"b","content":"second","createdAt":2,"updatedAt":2}]}))
}

/// 验证手动合并可同时撤销主副条目、笔记和第三方链接。
#[test]
fn manual_merge_restores_main_duplicate_notes_and_third_party_link_together() {
    let f = merge_fixture();
    let before = f.snapshot();
    let mut app = f.app();
    app.dispatch(UiAction::Governance(GovAction::MergeDedupeGroup {
        keep_id: PaperId::new("a").unwrap(),
        dup_ids: vec![PaperId::new("b").unwrap()],
    }));
    let after = f.snapshot();
    assert_eq!(
        after.notes.iter().find(|n| n.id == "n2").unwrap().paper_id,
        "a"
    );
    assert_eq!(
        after
            .papers
            .iter()
            .find(|p| p.id.as_str() == "c")
            .unwrap()
            .related_ids,
        ["a"]
    );
    assert_roundtrip(&f, &mut app, &before);
}

/// 验证合并全部重复组只需一次撤销重做。
#[test]
fn merge_all_groups_is_one_undo() {
    let f = merge_fixture();
    let before = f.snapshot();
    let mut app = f.app();
    app.dispatch(UiAction::Governance(GovAction::OpenDedupe));
    app.dispatch(UiAction::Governance(GovAction::MergeAllDedupe));
    assert_eq!(
        f.snapshot()
            .papers
            .iter()
            .filter(|p| p.deleted_at.is_some())
            .count(),
        2
    );
    assert_roundtrip(&f, &mut app, &before);
}

/// 验证部分保存冲突后撤销保留远端编辑并恢复其他项。
#[test]
fn undo_after_partial_conflict_preserves_remote_edit_and_restores_other_rows() {
    let f = Fixture::new(json!({"papers":[{"id":"a","title":"A"},{"id":"b","title":"B"}]}));
    let mut app = f.app();
    let mut remote = f.service();
    let mut p = remote.workspace().papers[0].clone();
    p.title = "remote".into();
    remote.upsert_paper(p);
    remote.save_incremental().unwrap().into_result().unwrap();
    check(&mut app, &["a", "b"]);
    let fx = app.dispatch(UiAction::Governance(GovAction::BulkAddTag("local".into())));
    assert!(fx.toast.unwrap().contains("冲突"));
    assert!(app.has_unsaved_library_changes());
    let partial = f.snapshot();
    assert_eq!(partial.papers[0].title, "remote");
    assert_eq!(partial.papers[1].tags, ["local"]);
    app.dispatch(UiAction::Undo);
    let reopened = f.snapshot();
    assert_eq!(reopened.papers[0].title, "remote");
    assert!(reopened.papers.iter().all(|p| p.tags.is_empty()));
    assert!(!app.view.can_undo && app.view.can_redo);
}

/// 验证标签重命名时颜色记录与文献修改共用撤销历史。
#[test]
fn tag_color_and_paper_changes_share_history() {
    let f = Fixture::new(
        json!({"papers":[{"id":"a","tags":["old"]},{"id":"b","tags":["old"]}],
        "tagColorRecords":[{"tag":"old","color":"#112233","updatedAt":1}]}),
    );
    let before = f.snapshot();
    let mut app = f.app();
    app.dispatch(UiAction::Governance(GovAction::RenameTag {
        from: "old".into(),
        to: "new".into(),
    }));
    assert_roundtrip(&f, &mut app, &before);
}
