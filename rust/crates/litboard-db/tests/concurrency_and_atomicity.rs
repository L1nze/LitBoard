//! 维度 3：跨连接并发冲突（`PRAGMA data_version` + `LITBOARD_CONFLICT`）、单事务失败回滚与 WAL checkpoint。

#![forbid(unsafe_code)]

use litboard_core::{WorkspaceSignatures, workspace_signatures};
use litboard_db::{DbError, LibraryDb, WorkspaceDelta};
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, TagColorRecordSnapshot, WorkspaceSnapshot,
};
use rusqlite::Connection;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时测试目录。
fn iso_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("litboard-db-conc-{tag}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// 构造最小文献快照。
fn make_paper(id: &str, title: &str) -> PaperSnapshot {
    serde_json::from_value(json!({
        "id": id, "key": id, "title": title, "year": 2025,
        "tags": ["Rust"], "status": "reading", "addedAt": 1000, "updatedAt": 1000
    }))
    .expect("paper")
}

/// 构造两篇文献的初始工作区并返回基线签名。
fn seed_two_papers(db: &mut LibraryDb) -> (WorkspaceSnapshot, WorkspaceSignatures) {
    let ws = WorkspaceSnapshot {
        papers: vec![make_paper("p1", "Title One"), make_paper("p2", "Title Two")],
        notes: vec![], folders: vec![], saved_searches: vec![],
        tag_colors: BTreeMap::new(), tag_color_records: vec![],
    };
    let sigs = db.replace_state(ws).expect("seed");
    (db.load_state().expect("load"), sigs)
}

/// 构造独立测试笔记。
fn make_note(id: &str, title: &str) -> NoteSnapshot {
    NoteSnapshot {
        id: id.into(), paper_id: String::new(), source_library_id: None, zotero_key: None,
        title: title.into(), content: "body".into(), format: "markdown".into(),
        source_markdown: None, source_html: None, source_meta: None, assets: None,
        created_at: 2000, updated_at: 2000, deleted_at: None,
    }
}

#[test]
fn dual_conn_conflict_returns_litboard_conflict_and_preserves_b() {
    let dir = iso_dir("dual-conflict");
    let (mut db_a, mut db_b) = (LibraryDb::open(&dir).expect("a"), LibraryDb::open(&dir).expect("b"));
    let (ws0, base) = seed_two_papers(&mut db_a);
    let (_, warm_base) = db_a.load_state_with_signatures().expect("warm a");
    assert_eq!(warm_base, base);
    let ver_before = db_a.data_version().expect("ver before");

    let mut ws_b = db_b.load_state().expect("load b");
    ws_b.papers[0].title = "Committed By B".into();
    assert_eq!(db_b.save_state(ws_b, Some(&base)).expect("save b").papers_written, 1);
    assert!(db_a.data_version().expect("ver after") > ver_before, "data_version 应递增");

    let mut ws_a = ws0;
    ws_a.papers[0].title = "Stale Edit From A".into();
    ws_a.papers[1].title = "Non-Conflicting Edit On P2".into();
    let ra = db_a.save_state(ws_a, Some(&base)).expect("save a");
    assert_eq!((ra.error_code(), ra.papers_written), (Some("LITBOARD_CONFLICT"), 1));
    let err = ra.into_result().expect_err("must yield LITBOARD_CONFLICT");
    assert!(matches!(err, DbError::Conflict(_)) && err.to_string().starts_with("LITBOARD_CONFLICT:"));

    let after = db_a.load_state().expect("reload");
    assert_eq!(after.papers.iter().find(|p| p.id.as_str() == "p1").unwrap().title, "Committed By B");
    assert_eq!(after.papers.iter().find(|p| p.id.as_str() == "p2").unwrap().title, "Non-Conflicting Edit On P2");
    drop((db_a, db_b));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn delta_save_detects_cross_conn_conflict_and_allows_disjoint_collections() {
    let dir = iso_dir("delta-conflict");
    let (mut db_a, mut db_b) = (LibraryDb::open(&dir).expect("a"), LibraryDb::open(&dir).expect("b"));
    let (ws0, base) = seed_two_papers(&mut db_a);
    let _ = db_a.load_state_with_signatures().expect("warm a");

    let (mut p1_b, mut p1_a) = (ws0.papers[0].clone(), ws0.papers[0].clone());
    p1_b.title = "B Delta Title".into();
    p1_a.title = "A Stale Delta".into();
    let rb = db_b.save_delta(&WorkspaceDelta { papers: vec![p1_b.clone()], notes: vec![make_note("n_b", "B Note")], ..Default::default() }, Some(&base)).expect("delta b");
    assert_eq!((rb.papers_written, rb.notes_written), (1, 1));

    let ra = db_a.save_delta(&WorkspaceDelta {
        papers: vec![p1_a],
        folders: vec![FolderSnapshot { id: "f_a".into(), name: "A".into(), parent_id: String::new(), sort_index: 0, updated_at: 2100, deleted_at: None }],
        tag_color_records: vec![TagColorRecordSnapshot { tag: "Rust".into(), color: "#123456".into(), updated_at: 2100, deleted_at: None }],
        ..Default::default()
    }, Some(&base)).expect("delta a");
    assert_eq!((ra.error_code(), ra.folders_written, ra.tag_colors_written), (Some("LITBOARD_CONFLICT"), 1, 1));

    let r_same = db_a.save_delta(&WorkspaceDelta { papers: vec![p1_b], ..Default::default() }, Some(&base)).expect("same");
    assert!(r_same.conflicts.is_empty() && r_same.papers_written == 0);
    assert!(db_a.record_read_at("p1", 99999).expect("read_at"));
    let final_ws = db_a.load_state().expect("final");
    assert_eq!((final_ws.notes.len(), final_ws.folders.len()), (1, 1));
    assert_eq!(final_ws.papers.iter().find(|p| p.id.as_str() == "p1").unwrap().title, "B Delta Title");
    drop((db_a, db_b));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn failed_transaction_rolls_back_atomically_and_wal_checkpoint_truncates() {
    let dir = iso_dir("tx-rollback-wal");
    let mut db = LibraryDb::open(&dir).expect("open");
    let (ws0, base) = seed_two_papers(&mut db);
    let raw = Connection::open(db.path()).expect("raw");
    raw.execute_batch("CREATE TRIGGER abort_poison_tag BEFORE INSERT ON tags WHEN NEW.tag = '__FAIL_TX__' BEGIN SELECT RAISE(ABORT, 'injected'); END;").expect("trigger");

    let mut failing = ws0.clone();
    failing.papers[0].title = "Half Written Paper 1".into();
    failing.papers[1].tags.push("__FAIL_TX__".into());
    assert!(matches!(db.save_state(failing, Some(&base)).expect_err("rollback"), DbError::Io(_)));
    let after_abort = db.load_state().expect("after rollback");
    assert_eq!((after_abort.papers[0].title.as_str(), workspace_signatures(&after_abort)), ("Title One", base.clone()));

    raw.execute_batch("DROP TRIGGER abort_poison_tag;").expect("drop trigger");
    drop(raw);
    let mut ok_ws = ws0;
    ok_ws.papers[0].title = "Clean Commit After Rollback".into();
    assert_eq!(db.save_state(ok_ws, Some(&base)).expect("commit").papers_written, 1);
    db.checkpoint_wal().expect("checkpoint wal");
    let wal_path = dir.join("litboard.sqlite-wal");
    if wal_path.exists() { assert_eq!(fs::metadata(&wal_path).expect("wal meta").len(), 0); }
    drop(db);
    assert_eq!(LibraryDb::open(&dir).expect("reopen").load_state().expect("load").papers[0].title, "Clean Commit After Rollback");
    let _ = fs::remove_dir_all(&dir);
}

/// 同步只读检查不能改库，过期缓存或过期版本均须拒绝。
#[test]
fn verify_sync_base_checks_cached_and_external_changes() {
    let dir = iso_dir("sync-version");
    let mut a = LibraryDb::open(&dir).unwrap();
    let (_, base) = seed_two_papers(&mut a);
    let revision = a.commit_revision();
    let version = a.data_version().unwrap();
    a.verify_sync_base(&base, version).unwrap();
    assert_eq!(a.commit_revision(), revision);
    let mut b = LibraryDb::open(&dir).unwrap();
    let mut next = b.load_state().unwrap();
    next.papers[0].title = "Another window".into();
    let latest = b.replace_state(next).unwrap();
    let fresh_version = a.data_version().unwrap();
    assert_ne!(fresh_version, version);
    assert!(a.verify_sync_base(&latest, version).is_err());
    assert!(a.verify_sync_base(&base, fresh_version).is_err());
    a.verify_sync_base(&latest, fresh_version).unwrap();
    assert_eq!(a.commit_revision(), revision);
    drop((a, b));
    fs::remove_dir_all(dir).unwrap();
}
