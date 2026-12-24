//! 用临时 SQLite 表验证自动写入的事务守卫与恢复隔离。
use litboard_search::{AutoIndexOutcome, FulltextEntry, FulltextStore, SavedAttachmentIdentity, init_fulltext_schema};
use rusqlite::Connection;

struct Fixture {
    dir: tempfile::TempDir,
    store: FulltextStore,
    identity: SavedAttachmentIdentity,
}

impl Fixture {
    /// 创建含已提交PDF附件的临时全文库。
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("litboard.sqlite");
        let conn = Connection::open(path).unwrap();
        init_fulltext_schema(&conn).unwrap();
        conn.execute_batch("ALTER TABLE attachments ADD COLUMN fingerprint TEXT;
            ALTER TABLE attachments ADD COLUMN added_at INTEGER;
            INSERT INTO papers(id,title) VALUES('p1','Paper');").unwrap();
        let identity = SavedAttachmentIdentity {
            paper_id: "p1".into(), attachment_id: "att1".into(), kind: "pdf".into(), path: "synthetic.pdf".into(), fingerprint: "ab".repeat(32), added_at: 10,
        };
        conn.execute("INSERT INTO attachments(paper_id,id,kind,path,fingerprint,added_at) VALUES(?1,?2,?3,?4,?5,?6)",
            rusqlite::params![identity.paper_id, identity.attachment_id, identity.kind, identity.path, identity.fingerprint, identity.added_at]).unwrap();
        drop(conn);
        let store = FulltextStore::open_library(dir.path()).unwrap();
        Self { dir, store, identity }
    }

    /// 构造指定抽取方式及正文内容的测试全文条目。
    fn entry(&self, method: &str, text: &str) -> FulltextEntry {
        FulltextEntry { paper_id: self.identity.paper_id.clone(), attachment_id: self.identity.attachment_id.clone(), fingerprint: self.identity.fingerprint.clone(), method: method.into(), pages: vec![text.into()], updated_at: 100 }
    }

    /// 打开临时全文库的另一数据库连接。
    fn database(&self) -> Connection { Connection::open(self.dir.path().join("litboard.sqlite")).unwrap() }
    /// 查询测试附件现有全文索引记录。
    fn found(&self) -> Option<litboard_search::FulltextRecord> { self.store.get("p1", "att1", false).unwrap() }
}

/// 验证附件移动、删除、替换或恢复后拒绝旧索引提交。
#[test]
fn moved_deleted_replaced_or_restored_attachment_rejects_stale_transaction() {
    for sql in [
        "UPDATE attachments SET path='new-path' WHERE id='att1'",
        "UPDATE attachments SET paper_id='p2' WHERE id='att1'",
        "UPDATE papers SET deleted_at=42 WHERE id='p1'",
        "DELETE FROM attachments WHERE id='att1'",
        "UPDATE attachments SET fingerprint='different' WHERE id='att1'",
        "UPDATE attachments SET added_at=20 WHERE id='att1'",
        "BEGIN; CREATE TEMP TABLE copied AS SELECT * FROM attachments; DELETE FROM attachments; INSERT INTO attachments SELECT * FROM copied; COMMIT;",
    ] {
        let fx = Fixture::new();
        let guard = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
        fx.database().execute_batch(sql).unwrap();
        assert!(!fx.store.commit_auto_index(guard, &fx.entry("extract", "Late Body"), || false).unwrap(), "{sql}");
        assert!(fx.found().is_none());
    }
}

/// 验证抽取期间同连接新增OCR正文也受写入保护。
#[test]
fn ocr_added_during_extraction_is_rechecked_even_on_same_connection() {
    let fx = Fixture::new();
    let guard = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
    fx.store.put(&fx.entry("ocr", "New OCR")).unwrap();
    assert!(!fx.store.commit_auto_index(guard, &fx.entry("extract", "Late Text"), || false).unwrap());
    assert_eq!(fx.found().unwrap().pages, ["New OCR"]);
}

/// 验证事务取消时正文及全文检索记录一起回滚。
#[test]
fn cancelled_transaction_rolls_back_text_and_fts_together() {
    let fx = Fixture::new();
    let guard = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
    let checks = std::cell::Cell::new(0);
    let cancelled = || { checks.set(checks.get() + 1); checks.get() >= 3 };
    assert!(!fx.store.commit_auto_index(guard, &fx.entry("extract", "LateIndexNeedle"), cancelled).unwrap());
    assert!(fx.found().is_none());
    let count: i64 = fx.database().query_row("SELECT COUNT(*) FROM pdf_fts WHERE paper_id='p1'", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 0);
}

/// 普通元数据写入只发出重新准备信号，旧页不能提交。
#[test]
fn unrelated_edit_allows_a_fresh_attempt() {
    let fx = Fixture::new();
    fx.database().execute("INSERT INTO papers(id,title) VALUES('p2','Other')", []).unwrap();
    let guard = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
    fx.database().execute("UPDATE papers SET title='Edited' WHERE id='p2'", []).unwrap();
    let result = fx.store.commit_auto_index_with_outcome(guard, &fx.entry("extract", "Old extraction"), || false).unwrap();
    assert_eq!(result, AutoIndexOutcome::RetryFresh);
    assert!(fx.found().is_none());
    let fresh = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
    let result = fx.store.commit_auto_index_with_outcome(fresh, &fx.entry("extract", "Fresh extraction"), || false).unwrap();
    assert_eq!(result, AutoIndexOutcome::Written);
    assert_eq!(fx.found().unwrap().pages, ["Fresh extraction"]);
}

/// 相同身份恢复也使旧抽取结果失效，换连接的守卫完全失效。
#[test]
fn restore_and_reopen_never_commit_old_prepared_pages() {
    let fx = Fixture::new();
    let guard = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
    fx.database().execute_batch("BEGIN; CREATE TEMP TABLE copied AS SELECT * FROM attachments;
        DELETE FROM attachments; INSERT INTO attachments SELECT * FROM copied; COMMIT;").unwrap();
    let result = fx.store.commit_auto_index_with_outcome(guard, &fx.entry("extract", "Stale extraction"), || false).unwrap();
    assert_eq!(result, AutoIndexOutcome::RetryFresh);
    let guard = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
    let reopened = FulltextStore::open_library(fx.dir.path()).unwrap();
    let result = reopened.commit_auto_index_with_outcome(guard, &fx.entry("extract", "Stale connection"), || false).unwrap();
    assert_eq!(result, AutoIndexOutcome::Skipped);
    assert!(fx.found().is_none());
}

/// 外部 OCR、撤销身份和取消都终止尝试，版本变化不触发重试。
#[test]
fn invalid_targets_and_cancellation_do_not_request_retry() {
    for sql in [
        "INSERT INTO pdf_text(paper_id,attachment_id,method) VALUES('p1','att1','ocr')",
        "INSERT INTO pdf_text(paper_id,attachment_id,method) VALUES('p1','','ocr')",
        "UPDATE attachments SET path='different' WHERE id='att1'",
    ] {
        let fx = Fixture::new();
        let guard = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
        fx.database().execute_batch(sql).unwrap();
        let result = fx.store.commit_auto_index_with_outcome(guard, &fx.entry("extract", "Stale extraction"), || false).unwrap();
        assert_eq!(result, AutoIndexOutcome::Skipped, "{sql}");
    }
    let fx = Fixture::new();
    let guard = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
    fx.database().execute("UPDATE papers SET title='Edited' WHERE id='p1'", []).unwrap();
    let result = fx.store.commit_auto_index_with_outcome(guard, &fx.entry("extract", "Cancelled"), || true).unwrap();
    assert_eq!(result, AutoIndexOutcome::Skipped);
    assert!(fx.found().is_none());
}

/// 验证已核实附件写入成功且有索引后不再重复补齐。
#[test]
fn verified_saved_attachment_writes_once() {
    let fx = Fixture::new();
    let guard = fx.store.begin_auto_index(fx.identity.clone()).unwrap().unwrap();
    assert!(fx.store.commit_auto_index(guard, &fx.entry("extract", "IndexNeedle"), || false).unwrap());
    assert_eq!(fx.found().unwrap().pages, ["IndexNeedle"]);
    assert!(fx.store.begin_auto_index(fx.identity.clone()).unwrap().is_none());
}
