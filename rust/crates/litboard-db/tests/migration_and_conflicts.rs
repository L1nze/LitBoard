//! 验证 `litboard-db` v1→v8 自动迁移、增量保存冲突检测、级联硬删除与 fail-closed 损坏保护。

use litboard_core::workspace_signatures;
use litboard_db::{DB_VERSION, DbError, LibraryDb};
use rusqlite::Connection;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    std::env::temp_dir().join(format!("litboard-db-{tag}-{nanos}"))
}

#[test]
fn migrates_legacy_v1_fixture_to_v8_with_pre_migration_backup() {
    let dir = temp_dir("v1");
    fs::create_dir_all(&dir).expect("mkdir");
    let db_file = dir.join("litboard.sqlite");
    let sql = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/rust-migration/fixtures/sqlite-v1-seed.sql"),
    ).expect("read v1 sql");
    let seed = Connection::open(&db_file).expect("open seed");
    seed.execute_batch(&sql).expect("seed v1");
    drop(seed);

    let db = LibraryDb::open(&dir).expect("migrate v1 -> v8");
    let ws = db.load_state().expect("load migrated");
    assert_eq!(ws.papers.len(), 1);
    assert_eq!(ws.papers[0].status, "reading");
    assert_eq!(ws.notes.len(), 1);
    assert_eq!(ws.notes[0].id, "nlegacy_p_v1_legacy");
    assert!(dir.join("litboard.sqlite.pre-v4.bak").exists());
    drop(db);

    let verify = Connection::open(&db_file).expect("verify conn");
    let ver: i64 = verify.query_row("PRAGMA user_version", [], |r| r.get(0)).expect("ver");
    assert_eq!(ver, DB_VERSION);
    let has_vec: Option<i64> = verify
        .query_row("SELECT 1 FROM sqlite_master WHERE name='paper_vec'", [], |r| r.get(0))
        .ok();
    assert!(has_vec.is_none());
    drop(verify);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn incremental_save_detects_concurrent_conflict_and_delete_cascades() {
    let dir = temp_dir("conflict");
    let mut db = LibraryDb::open(&dir).expect("open");
    let ws0: litboard_model::WorkspaceSnapshot = serde_json::from_str(
        &fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/rust-migration/fixtures/workspace-snapshot-v8.json"),
        ).expect("v8 json"),
    ).expect("parse v8");
    let base = db.replace_state(ws0.clone()).expect("seed");

    let mut remote = db.load_state().expect("load");
    remote.papers[0].title = "Remote Title".into();
    let r1 = db.save_state(remote, Some(&base)).expect("remote save");
    assert_eq!(r1.papers_written, 1);

    let mut stale_local = ws0;
    stale_local.papers[0].title = "Local Conflicting Title".into();
    let r2 = db.save_state(stale_local, Some(&base)).expect("conflict check");
    assert_eq!(r2.conflicts.len(), 1);
    assert_eq!(r2.conflicts[0].collection, "papers");
    assert_eq!(db.load_state().expect("still remote").papers[0].title, "Remote Title");

    db.set_setting("readpos:p_active_1:att_pdf_1", &serde_json::json!({"page": 4})).expect("rp");
    db.delete_paper("p_active_1").expect("cascade delete");
    assert!(db.get_setting("readpos:p_active_1:att_pdf_1").expect("rp gone").is_none());
    let after = db.load_state().expect("after delete");
    assert!(!after.papers.iter().any(|p| p.id.as_str() == "p_active_1"));
    assert!(!workspace_signatures(&after).papers.contains_key("p_active_1"));
    drop(db);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn detects_conflict_across_separate_db_connections_via_data_version() {
    let dir = temp_dir("cross-conn");
    let mut db_a = LibraryDb::open(&dir).expect("open a");
    let mut db_b = LibraryDb::open(&dir).expect("open b");
    let ws0: litboard_model::WorkspaceSnapshot = serde_json::from_str(
        &fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/rust-migration/fixtures/workspace-snapshot-v8.json"),
        ).expect("v8 json"),
    ).expect("parse v8");
    let base = db_a.replace_state(ws0.clone()).expect("seed on a");
    // 先在连接 A 上执行一次无变更保存以预热 signatures_cache
    let warm = db_a.save_state(ws0.clone(), Some(&base)).expect("warm a");
    assert!(warm.conflicts.is_empty());

    // 连接 B 并发修改同一篇文献并提交
    let mut ws_b = db_b.load_state().expect("load b");
    ws_b.papers[0].title = "Modified By Connection B".into();
    let rb = db_b.save_state(ws_b, Some(&base)).expect("save b");
    assert_eq!(rb.papers_written, 1);

    // 连接 A 尝试基于旧基线写入不同标题，必须感知 data_version 变化并检出冲突
    let mut ws_a = ws0;
    ws_a.papers[0].title = "Conflicting Edit From A".into();
    let ra = db_a.save_state(ws_a, Some(&base)).expect("save a");
    assert_eq!(ra.conflicts.len(), 1);
    assert_eq!(db_a.load_state().expect("reload").papers[0].title, "Modified By Connection B");
    drop((db_a, db_b));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fails_closed_on_orphan_wal_and_corrupt_db() {
    let dir = temp_dir("corrupt");
    fs::create_dir_all(&dir).expect("mkdir");
    fs::write(dir.join("litboard.sqlite-wal"), b"orphan wal bytes").expect("wal");
    let err = LibraryDb::open(&dir).err().expect("must fail on orphan wal");
    assert!(matches!(err, DbError::Corrupt(_)));
    assert!(dir.join("litboard.sqlite-wal").exists());
    let _ = fs::remove_dir_all(&dir);
}
