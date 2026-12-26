//! 本地存储加固回归：目录归属归一化、跨连接全文写入、原子软删除与磁盘重载。

#![forbid(unsafe_code)]

use litboard_db::DbError;
use litboard_library::WorkspaceService;
use litboard_model::{FolderSnapshot, WorkspaceSnapshot, project_paper_notes};
use rusqlite::{Connection, params};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

struct IsoLib(PathBuf);

impl IsoLib {
    /// 创建带隔离目录的文献库夹具并写入初始工作区。
    fn seeded(tag: &str, value: serde_json::Value) -> Self {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("litboard-lib-harden-{tag}-{nanos}-{seq}"));
        fs::create_dir_all(&root).expect("mkdir");
        let ws: WorkspaceSnapshot = serde_json::from_value(value).expect("ws");
        WorkspaceService::open(&root, &root).expect("open").replace_all(ws).expect("seed");
        Self(root)
    }

    /// 打开当前夹具对应的工作区服务连接。
    fn open(&self) -> WorkspaceService {
        WorkspaceService::open(&self.0, &self.0).expect("open svc")
    }

    /// 模拟全文索引写入，使 SQLite data_version 递增。
    fn write_external_pdf_text(&self, paper_id: &str, att_id: &str) {
        let conn = Connection::open(self.0.join("litboard.sqlite")).expect("raw sqlite");
        conn.execute(
            "INSERT OR REPLACE INTO pdf_text(paper_id, attachment_id, fingerprint, updated_at)
             VALUES(?1, ?2, 'fp_ext', 9999)",
            params![paper_id, att_id],
        ).expect("insert pdf_text");
    }
}

impl Drop for IsoLib {
    /// 清理测试用临时目录。
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 构造一个带未裁剪空白名称的新目录。
fn new_folder(id: &str, name: &str, now: i64) -> FolderSnapshot {
    FolderSnapshot { id: id.into(), name: name.into(), parent_id: String::new(), sort_index: 0, updated_at: now, deleted_at: None }
}

/// 目录归属、外部全文索引写入、原子软删除和回收站标记全程零冲突。
#[test]
fn assigned_folder_pdf_text_soft_delete_and_trash_marks_succeed() {
    let lib = IsoLib::seeded("full-flow", json!({
        "papers": [{"id": "p1", "key": "k1", "title": "Alpha", "updatedAt": 100}],
        "notes": [{"id": "n1", "paperId": "p1", "title": "N", "content": "note text", "createdAt": 100, "updatedAt": 100}]
    }));
    let mut svc = lib.open();
    let paper = svc.workspace().papers[0].clone();
    svc.create_assigned_folder(new_folder("f1", "  Topic A  ", 200), paper).expect("assign");
    lib.write_external_pdf_text("p1", "att_x");

    assert_eq!(svc.soft_delete_papers_committed(&["p1"], 300).expect("soft delete"), 1);
    let mut marked = svc.workspace().papers[0].clone();
    marked.source_meta.insert("litboard.trashHiddenAt".into(), json!(300));
    project_paper_notes(std::slice::from_mut(&mut marked), &[]);
    let mut note = svc.workspace().notes[0].clone();
    note.deleted_at = Some(300);
    note.updated_at = 300;
    svc.save_trash_marks(vec![marked], vec![note], true).expect("trash marks");

    let reopened = lib.open();
    let saved = &reopened.workspace().papers[0];
    assert_eq!(reopened.workspace().folders[0].name, "Topic A");
    assert_eq!(saved.folder_ids, vec!["f1".to_string()]);
    assert_eq!(saved.deleted_at, Some(300));
    assert_eq!(saved.source_meta.get("litboard.trashHiddenAt").and_then(|v| v.as_i64()), Some(300));
    assert_eq!(reopened.workspace().notes[0].deleted_at, Some(300));
}

/// 真实外部修改触发冲突时，原子软删除报错且不污染内存工作区与脏标记。
#[test]
fn soft_delete_committed_keeps_memory_intact_on_external_conflict() {
    let lib = IsoLib::seeded("soft-del-conflict", json!({
        "papers": [{"id": "p1", "key": "k1", "title": "Original", "updatedAt": 100}]
    }));
    let (mut svc, mut remote) = (lib.open(), lib.open());
    let mut edited = remote.workspace().papers[0].clone();
    edited.title = "Remote Edit".into();
    remote.upsert_paper(edited);
    remote.save_incremental().expect("remote save").into_result().expect("ok");

    let err = svc.soft_delete_papers_committed(&["p1"], 500).unwrap_err();
    assert!(matches!(err, DbError::Conflict(_)));
    assert_eq!(svc.workspace().papers[0].deleted_at, None);
    assert!(!svc.has_unsaved_changes());
    assert_eq!(svc.history_flags(), (false, false));
}

/// 无关文献 A 的脏冲突不得阻塞干净回收站文献 B 的墓碑保存。
#[test]
fn unrelated_dirty_conflict_does_not_block_save_trash_marks() {
    let lib = IsoLib::seeded("decoupled-trash", json!({
        "papers": [
            {"id": "p_a", "key": "ka", "title": "Paper A", "updatedAt": 100},
            {"id": "p_b", "key": "kb", "title": "Paper B", "deletedAt": 200, "updatedAt": 200}
        ]
    }));
    let (mut svc, mut remote) = (lib.open(), lib.open());
    let mut remote_a = remote.workspace().papers[0].clone();
    remote_a.title = "Remote A".into();
    remote.upsert_paper(remote_a);
    remote.save_incremental().expect("remote").into_result().expect("ok");

    let mut local_a = svc.workspace().papers[0].clone();
    local_a.title = "Local Conflicting A".into();
    svc.upsert_paper(local_a);
    assert!(!svc.save_incremental().expect("save").conflicts.is_empty());
    assert!(svc.has_unsaved_changes());

    let mut trash_b = svc.workspace().papers[1].clone();
    trash_b.source_meta.insert("litboard.trashHiddenAt".into(), json!(200));
    svc.save_trash_marks(vec![trash_b], Vec::new(), true).expect("trash B ok");
    assert!(svc.has_unsaved_changes());

    let reopened = lib.open();
    let disk_b = reopened.workspace().papers.iter().find(|p| p.id.as_str() == "p_b").unwrap();
    assert_eq!(disk_b.source_meta.get("litboard.trashHiddenAt").and_then(|v| v.as_i64()), Some(200));
}

/// reload_from_disk 清除脏冲突状态并载入外部最新提交行。
#[test]
fn reload_from_disk_clears_conflict_and_loads_remote_rows() {
    let lib = IsoLib::seeded("reload-disk", json!({
        "papers": [{"id": "p1", "key": "k1", "title": "Initial", "updatedAt": 100}]
    }));
    let (mut svc, mut remote) = (lib.open(), lib.open());
    let mut remote_p = remote.workspace().papers[0].clone();
    remote_p.title = "Committed Remotely".into();
    remote.upsert_paper(remote_p);
    remote.save_incremental().expect("remote").into_result().expect("ok");

    let mut local_p = svc.workspace().papers[0].clone();
    local_p.title = "Conflicting Local".into();
    svc.upsert_paper(local_p);
    assert!(!svc.save_incremental().expect("save").conflicts.is_empty());
    assert!(svc.has_unsaved_changes());

    svc.reload_from_disk().expect("reload");
    assert!(!svc.has_unsaved_changes());
    assert_eq!(svc.history_flags(), (false, false));
    assert_eq!(svc.workspace().papers[0].title, "Committed Remotely");

    let mut follow_up = svc.workspace().papers[0].clone();
    follow_up.title = "Clean Follow Up".into();
    svc.upsert_paper(follow_up);
    svc.save_incremental().expect("follow up").into_result().expect("no conflict");
}

/// 为干净文献创建归属目录时保留其他无关文献的脏状态。
#[test]
fn create_assigned_folder_preserves_unrelated_dirty_flags() {
    let lib = IsoLib::seeded("keep-dirty", json!({
        "papers": [
            {"id": "p1", "key": "k1", "title": "Dirty P1", "updatedAt": 100},
            {"id": "p2", "key": "k2", "title": "Clean P2", "updatedAt": 100}
        ]
    }));
    let mut svc = lib.open();
    let mut p1 = svc.workspace().papers[0].clone();
    p1.title = "Unsaved P1".into();
    svc.upsert_paper(p1);
    assert!(svc.has_unsaved_changes());

    let p2 = svc.workspace().papers[1].clone();
    svc.create_assigned_folder(new_folder("f2", "Clean Folder", 300), p2).expect("assign p2");
    assert!(svc.has_unsaved_changes());
    assert_eq!(svc.save_incremental().expect("flush p1").papers_written, 1);
}
