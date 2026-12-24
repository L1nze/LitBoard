//! 文献写入事务内的重复附件索引清理回归。

use litboard_core::{WorkspaceSignatures, dedupe_import_attachments};
use litboard_db::{DbError, LibraryDb, SaveReceipt, WorkspaceDelta};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use rusqlite::{Connection, params};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempLibrary(PathBuf);

impl TempLibrary {
    /// 生成隔离附件索引测试的临时库路径。
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Self(std::env::temp_dir().join(format!("litboard-attachment-index-{stamp}")))
    }
}

impl Drop for TempLibrary {
    /// 释放临时库时删除测试目录。
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 构造含重复、同指纹及独立附件的合成题录。
fn paper(id: &str) -> PaperSnapshot {
    let fp = "a".repeat(64);
    serde_json::from_value(json!({
        "id":id, "title":id, "key":id, "attachments":[
            {"id":"main","kind":"pdf","path":"C:/synthetic/main.pdf","fingerprint":fp},
            {"id":"copy","kind":"pdf","path":"D:/synthetic/copy.pdf","fingerprint":fp},
            {"id":"alias","kind":"pdf","path":"d:/synthetic/copy.pdf"},
            {"id":"retained","kind":"pdf","path":"E:/synthetic/retained.pdf","fingerprint":fp},
            {"id":"distinct","kind":"pdf","path":"C:/synthetic/distinct.pdf","fingerprint":"b".repeat(64)}
        ]
    })).unwrap()
}

/// 初始化两篇文献及各类附件的测试索引。
fn seed(dir: &Path) -> (LibraryDb, WorkspaceSnapshot, WorkspaceSignatures) {
    let mut db = LibraryDb::open(dir).unwrap();
    let mut ws: WorkspaceSnapshot = serde_json::from_str("{}").unwrap();
    ws.papers = vec![paper("p1"), paper("p2")];
    let sigs = db.replace_state(ws).unwrap();
    let ws = db.load_state().unwrap();
    let conn = Connection::open(db.path()).unwrap();
    for pid in ["p1", "p2"] {
        for id in [
            "main", "copy", "alias", "retained", "distinct", "", "detached",
        ] {
            seed_index(&conn, pid, id);
        }
    }
    (db, ws, sigs)
}

/// 为指定文献附件写入模拟正文及分页检索索引。
fn seed_index(conn: &Connection, pid: &str, id: &str) {
    let fingerprint = if matches!(id, "distinct" | "old invalid id") {
        "b"
    } else {
        "a"
    };
    conn.execute(
        "INSERT INTO pdf_text(paper_id,attachment_id,fingerprint,method,pages)
        VALUES(?1,?2,?3,'mupdf',NULL)",
        params![pid, id, fingerprint.repeat(64)],
    )
    .unwrap();
    for page in 0..2 {
        conn.execute(
            "INSERT INTO pdf_fts(paper_id,attachment_id,page,text)
            VALUES(?1,?2,?3,?4)",
            params![pid, id, page, format!("Synthetic index {pid} {id} {page}")],
        )
        .unwrap();
    }
}

/// 基于给定签名增量保存单篇题录并返回回执。
fn save_paper(db: &mut LibraryDb, paper: PaperSnapshot, base: &WorkspaceSignatures) -> SaveReceipt {
    db.save_delta(
        &WorkspaceDelta {
            papers: vec![paper],
            ..Default::default()
        },
        Some(base),
    )
    .unwrap()
    .into_result()
    .unwrap()
}

/// 从测试题录移除重复路径及其别名附件。
fn remove_redundant(paper: &mut PaperSnapshot) {
    paper
        .attachments
        .retain(|a| !matches!(a.id.as_str(), "copy" | "alias"));
}

/// 断言指定附件的正文及检索行数量符合预期。
fn assert_index(conn: &Connection, pid: &str, id: &str, expected: bool) {
    let text: i64 = conn
        .query_row(
            "SELECT count(*) FROM pdf_text WHERE paper_id=?1 AND attachment_id=?2",
            params![pid, id],
            |r| r.get(0),
        )
        .unwrap();
    let fts: i64 = conn
        .query_row(
            "SELECT count(*) FROM pdf_fts WHERE paper_id=?1 AND attachment_id=?2",
            params![pid, id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        (text, fts),
        if expected { (1, 2) } else { (0, 0) },
        "{pid}/{id}"
    );
}

/// 断言仅被归并的附件索引删除，其余索引保留。
fn assert_merged(conn: &Connection) {
    for id in ["copy", "alias"] {
        assert_index(conn, "p1", id, false);
    }
    for id in ["main", "retained", "distinct", "", "detached"] {
        assert_index(conn, "p1", id, true);
    }
    for id in [
        "main", "copy", "alias", "retained", "distinct", "", "detached",
    ] {
        assert_index(conn, "p2", id, true);
    }
}

/// 验证重启后仅已提交的淘汰附件索引被清理。
#[test]
fn duplicate_indexes_are_removed_only_for_committed_missing_ids_after_restart() {
    let dir = TempLibrary::new();
    let (mut db, mut ws, base) = seed(&dir.0);
    let raw = Connection::open(db.path()).unwrap();
    // 即使全文正文已缺失，也要删除被淘汰附件的孤立 FTS 行。
    raw.execute(
        "DELETE FROM pdf_text WHERE paper_id='p1' AND attachment_id='alias'",
        [],
    )
    .unwrap();
    db.set_setting("readpos:p1:copy", &json!({"page": 3}))
        .unwrap();
    remove_redundant(&mut ws.papers[0]);
    let receipt = db
        .save_state(ws, Some(&base))
        .unwrap()
        .into_result()
        .unwrap();
    assert_eq!(receipt.papers_written, 1);
    drop((db, raw));
    assert_reopened(&dir.0);
}

/// 重开库验证索引清理、主附件及阅读位置持久化。
fn assert_reopened(dir: &Path) {
    let reopened = LibraryDb::open(dir).unwrap();
    let raw = Connection::open(reopened.path()).unwrap();
    assert_merged(&raw);
    let paper = &reopened.load_state().unwrap().papers[0];
    assert_eq!(paper.attachments.len(), 3);
    assert_eq!(paper.attachments[0].id.as_str(), "main");
    assert_eq!(
        reopened.get_setting("readpos:p1:copy").unwrap(),
        Some(json!({"page":3}))
    );
}

/// 验证冲突题录保留索引，成功提交题录清理索引。
#[test]
fn conflicting_attachment_edit_does_not_remove_indexes() {
    let dir = TempLibrary::new();
    let (mut db, mut ws, base) = seed(&dir.0);
    let mut other = LibraryDb::open(&dir.0).unwrap();
    let mut remote = ws.papers[0].clone();
    remote.title = "Committed elsewhere".into();
    save_paper(&mut other, remote, &base);
    remove_redundant(&mut ws.papers[0]);
    remove_redundant(&mut ws.papers[1]);
    let receipt = db.save_state(ws, Some(&base)).unwrap();
    assert_eq!((receipt.conflicts.len(), receipt.papers_written), (1, 1));
    let raw = Connection::open(db.path()).unwrap();
    assert_original_indexes(&db, &raw);
    assert_index(&raw, "p2", "copy", false);
    assert_index(&raw, "p2", "alias", false);
    assert_index(&raw, "p2", "main", true);
}

/// 验证后续写入失败时附件与全文清理一并回滚。
#[test]
fn a_later_write_failure_rolls_back_attachment_and_fulltext_cleanup() {
    let dir = TempLibrary::new();
    let (mut db, mut ws, base) = seed(&dir.0);
    let raw = Connection::open(db.path()).unwrap();
    raw.execute_batch(
        "CREATE TRIGGER abort_poison_tag BEFORE INSERT ON tags
        WHEN NEW.tag = 'FAIL_INDEX_TX' BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    )
    .unwrap();
    remove_redundant(&mut ws.papers[0]);
    ws.papers[1].tags.push("FAIL_INDEX_TX".into());
    let delta = WorkspaceDelta {
        papers: ws.papers.clone(),
        ..Default::default()
    };
    assert!(matches!(
        db.save_delta(&delta, Some(&base)),
        Err(DbError::Io(_))
    ));
    assert_original_indexes(&db, &raw);
    raw.execute_batch("DROP TRIGGER abort_poison_tag").unwrap();
    retry_after_rollback(&mut db, ws, &base);
    assert_merged(&raw);
}

/// 移除测试故障标签后重试增量保存。
fn retry_after_rollback(db: &mut LibraryDb, mut ws: WorkspaceSnapshot, base: &WorkspaceSignatures) {
    ws.papers[1].tags.clear();
    let delta = WorkspaceDelta {
        papers: ws.papers,
        ..Default::default()
    };
    db.save_delta(&delta, Some(base))
        .unwrap()
        .into_result()
        .unwrap();
}

/// 断言原题录的附件数量及重复附件索引仍在。
fn assert_original_indexes(db: &LibraryDb, raw: &Connection) {
    assert_index(raw, "p1", "copy", true);
    assert_index(raw, "p1", "alias", true);
    assert_eq!(db.load_state().unwrap().papers[0].attachments.len(), 5);
}

/// 验证普通附件移除、撤销和主附件切换均保留索引。
#[test]
fn ordinary_attachment_undo_and_primary_switch_leave_independent_indexes_usable() {
    let dir = TempLibrary::new();
    let (mut db, ws, base) = seed(&dir.0);
    let raw = Connection::open(db.path()).unwrap();
    let mut next = ws.papers[0].clone();
    next.attachments.retain(|a| a.id.as_str() != "distinct");
    let receipt = save_paper(&mut db, next, &base);
    assert_index(&raw, "p1", "distinct", true);
    let restored = ws.papers[0].clone();
    let mut signatures = base.clone();
    signatures.papers.extend(receipt.signatures.papers);
    let receipt = save_paper(&mut db, restored.clone(), &signatures);
    signatures.papers.extend(receipt.signatures.papers);
    let mut switched = restored;
    switched.attachments.swap(0, 3);
    litboard_model::normalize_paper(&mut switched);
    save_paper(&mut db, switched, &signatures);
    assert_eq!(
        db.load_state().unwrap().papers[0].attachments[0]
            .id
            .as_str(),
        "retained"
    );
    assert_index(&raw, "p1", "distinct", true);
    assert_index(&raw, "p1", "main", true);
    assert_index(&raw, "p1", "retained", true);
    assert_index(&raw, "p1", "", true);
}

#[path = "attachment_index_cleanup/legacy.rs"]
mod legacy;
