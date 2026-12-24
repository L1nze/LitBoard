//! 哈希预检的路径信任及事务版本保护。

use crate::LibraryDb;
use litboard_model::WorkspaceSnapshot;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

struct RestoreFixture {
    root: PathBuf,
    known: PathBuf,
    fingerprint: String,
    db: LibraryDb,
    external: Connection,
    next: WorkspaceSnapshot,
}

impl RestoreFixture {
    /// 准备含可信、移动及网络路径的临时恢复库。
    fn new() -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("lb-restore-index-{stamp}-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let known = root.join("known.pdf");
        fs::write(&known, b"synthetic attachment").unwrap();
        let unknown = root.join("unknown.pdf");
        let fingerprint = "a".repeat(64);
        let previous = workspace(&known, &known, &fingerprint);
        let next = workspace(&known, &unknown, &fingerprint);
        let mut db = LibraryDb::open(&root).unwrap();
        db.replace_state(previous).unwrap();
        let external = Connection::open(db.path()).unwrap();
        seed_indexes(&external, &fingerprint);
        Self { root, known, fingerprint, db, external, next }
    }

    /// 关闭恢复测试库连接并删除临时目录。
    fn cleanup(self) {
        drop((self.db, self.external));
        fs::remove_dir_all(self.root).unwrap();
    }
}

/// 构造带指定附件路径和指纹的合成题录。
fn paper(id: &str, path: &Path, fingerprint: &str) -> Value {
    json!({"id": id, "title": id, "attachments": [{
        "id": format!("att_{id}"), "kind": "pdf", "path": path, "fingerprint": fingerprint
    }]})
}

/// 构造含未变、移动和网络附件的恢复快照。
fn workspace(known: &Path, moved: &Path, fingerprint: &str) -> WorkspaceSnapshot {
    let network = Path::new(r"\\test-invalid-server\share\file.pdf");
    serde_json::from_value(json!({"papers": [
        paper("same", known, fingerprint),
        paper("moved", moved, fingerprint),
        paper("network", network, fingerprint)
    ]})).unwrap()
}

/// 写入合成正文、全文索引及孤立检索行。
fn seed_indexes(conn: &Connection, fingerprint: &str) {
    for id in ["same", "moved", "network"] {
        let attachment = format!("att_{id}");
        conn.execute(
            "INSERT INTO pdf_text(paper_id, attachment_id, fingerprint) VALUES(?1,?2,?3)",
            params![id, attachment, fingerprint],
        ).unwrap();
        conn.execute(
            "INSERT INTO pdf_fts(paper_id, attachment_id, page, text) VALUES(?1,?2,0,'synthetic text')",
            params![id, attachment],
        ).unwrap();
    }
    conn.execute(
        "INSERT INTO pdf_fts(paper_id, attachment_id, page, text) VALUES('orphan','orphan',0,'orphan text')", []
    ).unwrap();
}

/// 统计正文表与全文检索表的行数。
fn index_counts(conn: &Connection) -> (i64, i64) {
    let count = |table: &str| {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get::<_, i64>(0)).unwrap()
    };
    (count("pdf_text"), count("pdf_fts"))
}

/// 验证恢复仅哈希可信路径，并发提交后拒绝替换。
#[test]
fn restore_hash_phase_rejects_untrusted_paths_and_concurrent_write() {
    let mut fixture = RestoreFixture::new();
    let (_, base) = fixture.db.load_state_with_signatures().unwrap();
    assert_concurrent_write_rejected(&mut fixture, &base);
    assert_verified_index_retained(&mut fixture, &base);
    fixture.cleanup();
}

/// 验证哈希期间外部提交导致恢复失败且索引保留。
fn assert_concurrent_write_rejected(fixture: &mut RestoreFixture, base: &litboard_core::WorkspaceSignatures) {
    let version = fixture.db.data_version().unwrap();
    let mut called = 0;
    let err = fixture.db.replace_state_checked(fixture.next.clone(), base, version, |path, fp| {
        assert_eq!(path, fixture.known);
        assert_eq!(fp, fixture.fingerprint);
        called += 1;
        // 哈希回调期间应允许其他连接提交。
        fixture.external.execute("UPDATE pdf_text SET updated_at=22 WHERE paper_id='same'", []).unwrap();
        true
    }).unwrap_err();
    assert_eq!(called, 1);
    assert!(err.to_string().contains("已变化"));
    assert_eq!(index_counts(&fixture.external), (3, 4));
}

/// 验证恢复后仅保留已核实附件的正文及检索行。
fn assert_verified_index_retained(fixture: &mut RestoreFixture, base: &litboard_core::WorkspaceSignatures) {
    let version = fixture.db.data_version().unwrap();
    fixture.db.replace_state_checked(fixture.next.clone(), base, version, |path, fp| {
        assert_eq!(path, fixture.known);
        assert_eq!(fp, fixture.fingerprint);
        true
    }).unwrap();
    assert_eq!(index_counts(&fixture.external), (1, 1));
}
