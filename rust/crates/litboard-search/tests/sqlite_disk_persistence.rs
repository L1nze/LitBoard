//! `litboard-search` 磁盘 WAL 持久化测试：验证 `has_cjk` 惰性回填落盘、`invalidate`/`clear` 事务一致性与重启检索。

#![forbid(unsafe_code)]

use litboard_search::{
    FulltextEntry, FulltextSearchOptions, FulltextStore, init_fulltext_schema, pack_pages,
};
use rusqlite::{Connection, params};
use std::path::Path;

/// 打开磁盘 WAL 模式连接并确保全文表结构就绪。
fn open_wal_store(path: &Path) -> FulltextStore {
    let conn = Connection::open(path).expect("open disk db");
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000;")
        .expect("pragmas");
    init_fulltext_schema(&conn).expect("init schema");
    FulltextStore::from_connection(conn, false)
}

#[test]
fn disk_wal_persists_fulltext_and_backfills_null_has_cjk_on_scan() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("fulltext.sqlite");
    {
        let store = open_wal_store(&db_path);
        let packed = pack_pages(&["这是需要惰性回填 has_cjk 的中文页".to_owned()]).expect("pack");
        store.connection().execute(
            "INSERT INTO pdf_text(paper_id, attachment_id, fingerprint, method, pages, updated_at, has_cjk)
             VALUES('p_cjk', 'a1', 'fp', 'mupdf', ?1, 100, NULL)",
            params![packed],
        ).expect("insert null has_cjk");
        let hit = store.search("回填", FulltextSearchOptions::default()).expect("cjk scan");
        assert_eq!(hit.hits.len(), 1);
    }

    let reopened = open_wal_store(&db_path);
    let flag: Option<i64> = reopened
        .connection()
        .query_row("SELECT has_cjk FROM pdf_text WHERE paper_id='p_cjk'", [], |r| r.get(0))
        .expect("query has_cjk");
    assert_eq!(flag, Some(1), "首次 CJK 扫描应惰性回填并持久化 has_cjk=1");
}

#[test]
fn invalidate_and_clear_keep_pdf_text_and_pdf_fts_synchronized_across_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("sync.sqlite");
    {
        let store = open_wal_store(&db_path);
        store.put(&FulltextEntry {
            paper_id: "p1".into(), attachment_id: "a1".into(), fingerprint: "f1".into(),
            method: "mupdf".into(), pages: vec!["Alpha synchronization token".into()], updated_at: 1,
        }).expect("put a1");
        store.put(&FulltextEntry {
            paper_id: "p1".into(), attachment_id: "a2".into(), fingerprint: "f2".into(),
            method: "mupdf".into(), pages: vec!["Beta synchronization token".into()], updated_at: 2,
        }).expect("put a2");
        store.invalidate("p1", Some("a1")).expect("invalidate a1");
    }

    let reopened = open_wal_store(&db_path);
    assert!(reopened.get("p1", "a1", false).expect("get a1").is_none());
    let hits = reopened.search("synchronization", FulltextSearchOptions::default()).expect("search");
    assert_eq!(hits.hits.len(), 1);
    assert_eq!(hits.hits[0].attachment_id, "a2");

    reopened.clear().expect("clear all");
    assert_eq!(reopened.stats().expect("stats").entries, 0);
    assert!(reopened.search("synchronization", FulltextSearchOptions::default()).expect("empty").hits.is_empty());
}
