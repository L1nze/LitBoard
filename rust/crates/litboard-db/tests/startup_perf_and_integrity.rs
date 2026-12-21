//! 大体积 SQLite 主库（~80MB 含 `pdf_text` BLOB）冷启动耗时基准与 fail-closed 完整性回归测试。

#![forbid(unsafe_code)]

use litboard_db::{DbError, LibraryDb, quick_check_healthy};
use rusqlite::{Connection, params};
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 在系统临时目录创建独立隔离测试目录（严禁触碰正式库）。
fn temp_dir(tag: &str) -> PathBuf {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let dir = std::env::temp_dir().join(format!("litboard-db-perf-{tag}-{ts}-{}", SEQ.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// 生成含约 `target_mb` MB `pdf_text` BLOB 的合法 v8 WAL 主库并返回文件大小。
fn seed_large_wal_db(dir: &Path, target_mb: usize) -> u64 {
    let db = LibraryDb::open(dir).expect("init v8 db");
    drop(db);
    let sqlite = dir.join("litboard.sqlite");
    let conn = Connection::open(&sqlite).expect("open raw");
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=OFF; BEGIN;").expect("tx");
    let blob: Vec<u8> = (0..(1024 * 1024)).map(|i| ((i * 131 + 17) & 0xff) as u8).collect();
    for i in 0..target_mb {
        let pid = format!("p_big_{i}");
        let pjson = format!(r#"{{"id":"{pid}","title":"Synthetic Paper {i}"}}"#);
        conn.execute("INSERT INTO papers(id,hash,data) VALUES(?1,'h',?2)", params![pid, pjson]).expect("paper");
        conn.execute("INSERT INTO pdf_text(paper_id,attachment_id,fingerprint,method,pages,updated_at) VALUES(?1,'a1','fp','pdfium',?2,100)", params![pid, &blob]).expect("blob");
    }
    conn.execute_batch("COMMIT; PRAGMA wal_checkpoint(TRUNCATE);").expect("commit");
    drop(conn);
    fs::metadata(&sqlite).expect("meta").len()
}

/// 测量 100 MB 级健康 WAL 主库的 `quick_check_healthy` 与 `LibraryDb::open` 耗时，并验证大库损坏仍 fail-closed。
#[test]
fn large_wal_db_startup_speed_and_fail_closed_integrity() {
    let dir = temp_dir("100mb");
    let size_bytes = seed_large_wal_db(&dir, 100);
    assert!(size_bytes >= 95 * 1024 * 1024, "expected >=95MB synthetic db, got {size_bytes}");
    let sqlite = dir.join("litboard.sqlite");

    let t_qc = Instant::now();
    assert!(quick_check_healthy(&sqlite), "healthy 100MB WAL db must pass quick_check_healthy");
    let qc_ms = t_qc.elapsed().as_secs_f64() * 1000.0;

    let t_open = Instant::now();
    let db = LibraryDb::open(&dir).expect("open 100MB WAL db");
    let open_ms = t_open.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(db.load_state().expect("load").papers.len(), 100);
    drop(db);
    println!("[DB_STARTUP_PERF] size={:.1}MB quick_check={qc_ms:.2}ms open={open_ms:.2}ms", size_bytes as f64 / 1_048_576.0);
    assert!(qc_ms < 25.0, "optimized quick_check_healthy too slow on 100MB db: {qc_ms:.2}ms");

    verify_large_db_truncation_and_header_corruption(&dir, &sqlite, size_bytes);
    let _ = fs::remove_dir_all(&dir);
}

/// 验证大体积主库被截断或页头损坏时严格 fail-closed，且原文件不被篡改。
fn verify_large_db_truncation_and_header_corruption(dir: &Path, sqlite: &Path, orig_len: u64) {
    let trunc_len = orig_len - 137;
    OpenOptions::new().write(true).open(sqlite).expect("open").set_len(trunc_len).expect("trunc");
    assert!(!quick_check_healthy(sqlite), "truncated 80MB db must fail quick_check_healthy");
    let err = LibraryDb::open(dir).err().expect("truncated 80MB db must fail closed");
    assert!(matches!(err, DbError::Corrupt(_)) && err.to_string().contains("LITBOARD_DB_CORRUPT"));
    assert_eq!(fs::metadata(sqlite).expect("meta").len(), trunc_len, "严禁改写截断后的大库");

    let mut f = OpenOptions::new().write(true).open(sqlite).expect("open");
    f.set_len(orig_len).expect("restore len");
    f.seek(SeekFrom::Start(0)).expect("seek");
    f.write_all(b"CORRUPT_HEADER_!").expect("corrupt header");
    drop(f);
    assert!(!quick_check_healthy(sqlite), "header-corrupted 80MB db must fail");
    assert!(matches!(LibraryDb::open(dir), Err(DbError::Corrupt(_))));
}
