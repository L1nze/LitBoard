//! 一致性快照的 WAL、独占安装与并发版本保护。

use litboard_db::{copy_database, copy_database_guarded};
use rusqlite::Connection;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// 在隔离目录验证热库一致性复制、版本核对与失败清理。
#[test]
fn copy_live_wal_checks_version_and_never_replaces_existing_files() {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("litboard-db-copy-{}-{time}", std::process::id()));
    fs::create_dir(&root).unwrap();
    assert_live_wal_copy(&root);
    fs::remove_dir_all(root).unwrap();
}

/// 保持源 WAL 写连接活跃，确认快照不被后续写入和复制覆盖。
fn assert_live_wal_copy(root: &Path) {
    let source = root.join("research.db");
    let target = root.join("target.db");
    let writer = Connection::open(&source).unwrap();
    writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE data(x INTEGER); INSERT INTO data VALUES(1);").unwrap();
    assert!(source.with_file_name("research.db-wal").is_file());
    let guard = copy_database_guarded(&source, &target).unwrap();
    let copied = Connection::open(&target).unwrap();
    assert_eq!(
        copied
            .query_row("SELECT x FROM data", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    guard.verify_unchanged().unwrap();
    writer.execute("INSERT INTO data VALUES(2)", []).unwrap();
    assert!(guard.verify_unchanged().is_err());
    assert!(copy_database(&source, &target).is_err());
    assert_eq!(
        copied
            .query_row("SELECT COUNT(*) FROM data", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_corrupt_copy_rejected(root);
    drop((copied, guard, writer));
}

/// 腐坏输入不能生成目标或遗留临时快照。
fn assert_corrupt_copy_rejected(root: &Path) {
    let corrupt = root.join("corrupt.db");
    let failed = root.join("failed.db");
    fs::write(&corrupt, b"not a sqlite file").unwrap();
    assert!(copy_database(&corrupt, &failed).is_err());
    assert!(!failed.exists());
    assert!(!fs::read_dir(root).unwrap().flatten().any(|item| {
        item.file_name()
            .to_string_lossy()
            .starts_with(".research-copy-")
    }));
}
