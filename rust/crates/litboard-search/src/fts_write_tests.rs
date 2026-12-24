//! 隔离库验证按内容表 B-tree 定位 FTS 页的性能和事务兼容性。
use super::*;
use crate::{FulltextStore, init_fulltext_schema};
use rusqlite::{OpenFlags, StatementStatus};

const BASELINE_DELETE: &str = "DELETE FROM pdf_fts WHERE paper_id=?1 AND attachment_id=?2";

/// 构造需覆盖的单页正文。
fn entry(paper: &str, attachment: &str, text: &str) -> FulltextEntry {
    FulltextEntry {
        paper_id: paper.into(), attachment_id: attachment.into(), fingerprint: "fp".into(),
        method: "extract".into(), pages: vec![text.into()], updated_at: 1,
    }
}

/// 模拟旧版直接写入 FTS 或仅丢失 pdf_text 的遗留页。
fn insert_fts(conn: &Connection, paper: &str, attachment: &str, text: &str) {
    conn.execute("INSERT INTO pdf_fts(paper_id,attachment_id,page,text) VALUES(?1,?2,0,?3)",
        params![paper, attachment, text]).unwrap();
}

/// 查询真实倒排索引，检测旧文本是否仍可命中。
fn hits(conn: &Connection, query: &str) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM pdf_fts WHERE pdf_fts MATCH ?1", [query], |r| r.get(0)).unwrap()
}

/// 查询辅助索引存在性，验证惰性创建、回滚和重建。
fn index_exists(conn: &Connection) -> bool {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='idx_pdf_fts_content_owner' AND type='index')", [], |r| r.get(0)).unwrap()
}

/// 正常写入、旧写入者和损坏的压缩正文共享同一归属索引。
#[test]
fn legacy_and_corrupt_entries_are_replaced_by_exact_owner_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("litboard.sqlite");
    let old = Connection::open(&path).unwrap();
    init_fulltext_schema(&old).unwrap();
    insert_fts(&old, "p", "a", "orphanneedle");
    insert_fts(&old, "p", "a", "orphanneedle");
    insert_fts(&old, "p", "", "legacyneedle");
    insert_fts(&old, "other", "a", "siblingneedle");
    assert!(!index_exists(&old));
    let read_only = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert!(FulltextStore::from_connection(read_only, true).get("p", "a", false).unwrap().is_none());
    assert!(!index_exists(&old));
    let store = FulltextStore::open_library(dir.path()).unwrap();
    assert!(!index_exists(&old));
    store.put(&entry("p", "a", "firstneedle")).unwrap();
    assert!(index_exists(&old));
    assert_eq!(hits(&old, "orphanneedle"), 0);
    old.execute("UPDATE pdf_text SET pages=x'00' WHERE paper_id='p' AND attachment_id='a'", []).unwrap();
    insert_fts(&old, "p", "a", "lateorphan");
    drop(store);
    let reopened = FulltextStore::open_library(dir.path()).unwrap();
    reopened.put(&entry("p", "a", "secondneedle")).unwrap();
    assert_eq!((hits(&old, "firstneedle"), hits(&old, "lateorphan")), (0, 0));
    assert_eq!((hits(&old, "legacyneedle"), hits(&old, "siblingneedle")), (1, 1));
    reopened.put(&entry("p", "", "newlegacy")).unwrap();
    assert_eq!((hits(&old, "legacyneedle"), hits(&old, "newlegacy"), hits(&old, "secondneedle")), (0, 1, 1));
    old.execute("INSERT INTO pdf_fts(pdf_fts) VALUES('integrity-check')", []).unwrap();
}

/// 初次建索引或已存在索引时，失败事务都保持旧正文与 FTS。
#[test]
fn lazy_index_and_page_replacement_roll_back_together() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = Connection::open(dir.path().join("litboard.sqlite")).unwrap();
    init_fulltext_schema(&legacy).unwrap();
    let store = FulltextStore::open_library(dir.path()).unwrap();
    let conn = store.connection();
    insert_fts(conn, "p", "a", "orphanneedle");
    for create_before in [false, true] {
        if create_before { conn.execute(ENSURE_OWNER_INDEX, []).unwrap(); }
        let tx = conn.unchecked_transaction().unwrap();
        crate::storage::write_pages(&tx, &entry("p", "a", "newneedle")).unwrap();
        assert!(index_exists(&tx));
        assert_eq!(hits(&tx, "orphanneedle"), 0);
        tx.rollback().unwrap();
        assert_eq!(index_exists(conn), create_before);
        assert!(store.get("p", "a", false).unwrap().is_none());
        assert_eq!((hits(conn, "orphanneedle"), hits(conn, "newneedle")), (1, 0));
    }
    drop(store);
    let reopened = FulltextStore::open_library(dir.path()).unwrap();
    let conn = reopened.connection();
    assert!(index_exists(conn));
    assert_eq!((hits(conn, "orphanneedle"), hits(conn, "newneedle")), (1, 0));
    reopened.put(&entry("p", "a", "finalneedle")).unwrap();
    assert_eq!((hits(conn, "orphanneedle"), hits(conn, "finalneedle")), (0, 1));
}

/// FTS5 虚表重建后允许继续按归属清理旧写入者的页。
#[test]
fn clear_drops_auxiliary_index_and_subsequent_write_recreates_it() {
    let store = FulltextStore::open_in_memory().unwrap();
    store.put(&entry("p", "a", "oldneedle")).unwrap();
    store.clear().unwrap();
    let conn = store.connection();
    assert!(!index_exists(conn));
    insert_fts(conn, "p", "a", "orphanneedle");
    store.put(&entry("p", "a", "newneedle")).unwrap();
    assert!(index_exists(conn));
    assert_eq!((hits(conn, "oldneedle"), hits(conn, "orphanneedle"), hits(conn, "newneedle")), (0, 0, 1));
}

/// 外部旧连接持有写锁时，新连接等待并删除已提交的同归属残留。
#[test]
fn concurrent_legacy_writer_and_new_store_share_content_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("litboard.sqlite");
    let old = Connection::open(&path).unwrap();
    init_fulltext_schema(&old).unwrap();
    old.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
    let store = FulltextStore::open_library(dir.path()).unwrap();
    store.put(&entry("p", "a", "initialneedle")).unwrap();
    let tx = old.unchecked_transaction().unwrap();
    insert_fts(&tx, "p", "a", "racingorphan");
    insert_fts(&tx, "p", "b", "siblingneedle");
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let reopened = FulltextStore::open_library(dir.path()).unwrap();
            barrier.wait();
            reopened.put(&entry("p", "a", "newneedle")).unwrap();
        });
        barrier.wait();
        tx.commit().unwrap();
        writer.join().unwrap();
    });
    assert_eq!((hits(&old, "racingorphan"), hits(&old, "initialneedle")), (0, 0));
    assert_eq!((hits(&old, "newneedle"), hits(&old, "siblingneedle")), (1, 1));
}

/// 用相同数据库内容执行删除并回滚，记录 SQLite 顶层 VM 步数。
fn delete_steps(conn: &Connection, sql: &str, paper: &str) -> (usize, i32) {
    let tx = conn.unchecked_transaction().unwrap();
    let result = {
        let mut stmt = tx.prepare(sql).unwrap();
        let deleted = stmt.execute(params![paper, "a"]).unwrap();
        (deleted, stmt.get_status(StatementStatus::VmStep))
    };
    tx.rollback().unwrap();
    result
}

/// 对五万页的追加和百页更新比较真实删除语句的 VM 步数。
#[test]
fn fifty_thousand_pages_use_rowid_lookup_for_append_and_update() {
    let store = FulltextStore::open_in_memory().unwrap();
    let conn = store.connection();
    conn.execute_batch("WITH RECURSIVE pages(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM pages WHERE i<50000)
        INSERT INTO pdf_fts(paper_id,attachment_id,page,text)
        SELECT printf('p%d',i/100), 'a', i%100, 'synthetic page text' FROM pages;").unwrap();
    let mut warmup = conn.prepare(ENSURE_OWNER_INDEX).unwrap();
    warmup.execute([]).unwrap();
    eprintln!("50k pages, first auxiliary B-tree: {} VM steps", warmup.get_status(StatementStatus::VmStep));
    warmup.reset_status(StatementStatus::VmStep);
    warmup.execute([]).unwrap();
    let ensure_steps = warmup.get_status(StatementStatus::VmStep);
    drop(warmup);
    for (paper, expected) in [("new", 0), ("p42", 100)] {
        let (old_count, baseline) = delete_steps(conn, BASELINE_DELETE, paper);
        let (new_count, optimized) = delete_steps(conn, DELETE_OWNED_PAGES, paper);
        eprintln!("50k pages, {paper}, deleted={old_count}: scan={baseline}, indexed={optimized}, ensure={ensure_steps} VM steps");
        assert_eq!(old_count, expected);
        assert_eq!(new_count, old_count);
        assert!(baseline > 100_000);
        assert!((optimized + ensure_steps) * 20 < baseline);
    }
    store.put(&entry("p42", "a", "replacementneedle")).unwrap();
    assert_eq!(hits(conn, "replacementneedle"), 1);
}
