//! 维度 1：Schema 迁移链（v1→v8、中间版本 v2–v7、缺列、旧 TEXT 全文、旧 tagColors、空库）与 fail-closed 损坏保护。

#![forbid(unsafe_code)]

use flate2::read::GzDecoder;
use litboard_db::{DB_VERSION, DbError, LibraryDb};
use litboard_model::WorkspaceSnapshot;
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

const V5_SEED_SQL: &str = "PRAGMA user_version = 5;
CREATE TABLE papers(id TEXT PRIMARY KEY, citekey TEXT, entry_type TEXT, title TEXT, year INTEGER, venue TEXT, doi TEXT, citations INTEGER, rating INTEGER, status TEXT, added_at INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL, data TEXT NOT NULL);
CREATE TABLE authors(paper_id TEXT NOT NULL, ord INTEGER NOT NULL, name TEXT NOT NULL, PRIMARY KEY(paper_id, ord));
CREATE TABLE tags(paper_id TEXT NOT NULL, tag TEXT NOT NULL, PRIMARY KEY(paper_id, tag));
CREATE TABLE tag_colors(tag TEXT PRIMARY KEY, color TEXT NOT NULL, updated_at INTEGER, deleted_at INTEGER);
CREATE TABLE folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT, sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL);
CREATE TABLE folder_items(paper_id TEXT NOT NULL, folder_id TEXT NOT NULL, PRIMARY KEY(paper_id, folder_id));
CREATE TABLE attachments(paper_id TEXT NOT NULL, id TEXT NOT NULL, kind TEXT, file_name TEXT, path TEXT, fingerprint TEXT, cloud_name TEXT, sync_signature TEXT, added_at INTEGER, source_library_id TEXT NOT NULL DEFAULT '', PRIMARY KEY(paper_id, id));
CREATE TABLE annotations(paper_id TEXT NOT NULL, id TEXT NOT NULL, type TEXT, color TEXT, page_index INTEGER, created_at INTEGER, updated_at INTEGER, attachment_id TEXT NOT NULL DEFAULT '', source_library_id TEXT NOT NULL DEFAULT '', zotero_key TEXT NOT NULL DEFAULT '', source_status TEXT NOT NULL DEFAULT '', PRIMARY KEY(paper_id, id));
CREATE TABLE notes(id TEXT PRIMARY KEY, paper_id TEXT NOT NULL DEFAULT '', title TEXT NOT NULL DEFAULT '', format TEXT NOT NULL DEFAULT 'markdown', created_at INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL, data TEXT NOT NULL, source_library_id TEXT NOT NULL DEFAULT '', source_html TEXT NOT NULL DEFAULT '', source_meta TEXT NOT NULL DEFAULT '{}');
CREATE TABLE saved_searches(id TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL, ast TEXT NOT NULL DEFAULT '', sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER);
CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE pdf_text(paper_id TEXT NOT NULL, attachment_id TEXT NOT NULL DEFAULT '', fingerprint TEXT, method TEXT, pages TEXT, updated_at INTEGER, PRIMARY KEY(paper_id, attachment_id));
CREATE VIRTUAL TABLE pdf_fts USING fts5(paper_id UNINDEXED, attachment_id UNINDEXED, page UNINDEXED, text, tokenize='trigram');
CREATE TABLE paper_vec(paper_id TEXT PRIMARY KEY, vec BLOB);
INSERT INTO pdf_text VALUES('p1','a1','fp1','mupdf','[\"page one\",\"中文页\"]',100);
INSERT INTO pdf_text VALUES('p2','a2','fp2','mupdf',NULL,100);
INSERT INTO paper_vec VALUES('p1', X'AABBCCDD');";

/// 创建隔离临时测试目录（绝不触碰真实用户目录）。
fn iso_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("litboard-db-mig-{tag}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

/// 读取 `docs/rust-migration/fixtures/` 下的 SQL 样本。
fn read_fixture(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/rust-migration/fixtures").join(name))
        .expect("read fixture")
}

/// 解压 gzip 字节串为 UTF-8 字符串。
fn gunzip_to_string(bytes: &[u8]) -> String {
    assert!(bytes.starts_with(&[0x1f, 0x8b]), "必须是 gzip BLOB");
    let mut dec = GzDecoder::new(bytes);
    let mut out = String::new();
    dec.read_to_string(&mut out).expect("gunzip");
    out
}

/// 用指定 SQL 文本初始化隔离数据库文件。
fn seed_sql(dir: &Path, sql: &str) {
    let conn = Connection::open(dir.join("litboard.sqlite")).expect("open seed");
    conn.execute_batch(sql).expect("exec seed");
}

#[test]
fn migrates_v1_fixture_idempotently_with_restorable_backup() {
    let dir = iso_dir("v1-idem");
    seed_sql(&dir, &read_fixture("sqlite-v1-seed.sql"));

    let db1 = LibraryDb::open(&dir).expect("first open migrates v1");
    let ws1 = db1.load_state().expect("load migrated");
    assert_eq!((ws1.papers.len(), ws1.notes.len(), ws1.folders.len()), (1, 1, 1));
    assert_eq!((ws1.saved_searches.len(), ws1.tag_color_records.len()), (1, 1));
    drop(db1);

    let bak = dir.join("litboard.sqlite.pre-v4.bak");
    assert!(bak.exists(), "应自动生成 .pre-v4.bak");
    let bak_bytes = fs::read(&bak).expect("read bak");
    let bak_conn = Connection::open(&bak).expect("backup must open independently");
    let bak_papers: i64 = bak_conn.query_row("SELECT COUNT(*) FROM papers", [], |r| r.get(0)).expect("count");
    assert_eq!(bak_papers, 1);
    drop(bak_conn);

    let db2 = LibraryDb::open(&dir).expect("reopen idempotent");
    assert_eq!(db2.load_state().expect("reload"), ws1);
    assert_eq!(fs::read(&bak).expect("bak unchanged"), bak_bytes);
    drop(db2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opens_v8_fixture_directly_without_backup_and_migrates_empty_and_v2() {
    let (dir_v8, empty_dir, v2_dir) = (iso_dir("v8-direct"), iso_dir("empty"), iso_dir("v2-partial"));
    seed_sql(&dir_v8, &read_fixture("sqlite-v8-seed.sql"));
    let db_v8 = LibraryDb::open(&dir_v8).expect("open v8");
    let ws_v8 = db_v8.load_state().expect("load v8");
    assert_eq!((ws_v8.papers.len(), ws_v8.notes.len()), (2, 3));
    assert!(!dir_v8.join("litboard.sqlite.pre-v4.bak").exists());
    drop(db_v8);

    let mut empty_db = LibraryDb::open(&empty_dir).expect("init empty");
    assert!(!empty_dir.join("litboard.sqlite.pre-v4.bak").exists());
    let legacy_colors = BTreeMap::from([("AI".to_owned(), "#FF5500".to_owned())]);
    empty_db.replace_state(WorkspaceSnapshot {
        papers: vec![], notes: vec![], folders: vec![], saved_searches: vec![],
        tag_colors: legacy_colors, tag_color_records: vec![],
    }).expect("save legacy tagColors");
    drop(empty_db);
    assert_eq!(LibraryDb::open(&empty_dir).unwrap().load_state().unwrap().tag_colors.get("AI").map(String::as_str), Some("#ff5500"));

    let v2_sql = read_fixture("sqlite-v1-seed.sql").replace("PRAGMA user_version = 1;", "PRAGMA user_version = 2;");
    seed_sql(&v2_dir, &format!("{v2_sql}\nALTER TABLE saved_searches ADD COLUMN updated_at INTEGER;"));
    assert_eq!(LibraryDb::open(&v2_dir).unwrap().load_state().unwrap().papers.len(), 1);
    let _ = (fs::remove_dir_all(&dir_v8), fs::remove_dir_all(&empty_dir), fs::remove_dir_all(&v2_dir));
}

#[test]
fn migrates_v5_text_pages_drops_paper_vec_and_adds_has_cjk() {
    let dir = iso_dir("v5-text-pages");
    seed_sql(&dir, V5_SEED_SQL);
    let db = LibraryDb::open(&dir).expect("migrate v5 -> v8");
    drop(db);
    assert!(dir.join("litboard.sqlite.pre-v6.bak").exists());

    let verify = Connection::open(dir.join("litboard.sqlite")).expect("verify");
    let ver: i64 = verify.query_row("PRAGMA user_version", [], |r| r.get(0)).expect("ver");
    assert_eq!(ver, DB_VERSION);
    let b1: Vec<u8> = verify.query_row("SELECT pages FROM pdf_text WHERE paper_id='p1'", [], |r| r.get(0)).expect("p1");
    let b2: Vec<u8> = verify.query_row("SELECT pages FROM pdf_text WHERE paper_id='p2'", [], |r| r.get(0)).expect("p2");
    assert_eq!(gunzip_to_string(&b1), r#"["page one","中文页"]"#);
    assert_eq!(gunzip_to_string(&b2), "[]");
    let vec_exists: Option<i64> = verify.query_row("SELECT 1 FROM sqlite_master WHERE name='paper_vec'", [], |r| r.get(0)).ok();
    assert!(vec_exists.is_none());
    let has_cjk_col: i64 = verify.query_row("SELECT COUNT(*) FROM pragma_table_info('pdf_text') WHERE name='has_cjk'", [], |r| r.get(0)).expect("col");
    assert_eq!(has_cjk_col, 1);
    drop(verify);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_json_in_papers_notes_and_saved_searches_fails_closed() {
    for (tag, sql) in [
        ("bad-paper", "INSERT INTO papers(id,hash,data) VALUES('p_bad','h','{corrupt-paper');"),
        ("bad-note", "INSERT INTO notes(id,paper_id,title,format,hash,data) VALUES('n_bad','','t','markdown','h','{corrupt-note');"),
        ("bad-search", "INSERT INTO saved_searches(id,name,query,ast,sort_index) VALUES('ss_bad','Bad','tag:x','{corrupt-ast',0);"),
    ] {
        let dir = iso_dir(tag);
        drop(LibraryDb::open(&dir).expect("init valid v8"));
        seed_sql(&dir, sql);
        let reopened = LibraryDb::open(&dir).expect("sqlite page still healthy");
        let err = reopened.load_state().expect_err("corrupt json must fail closed");
        assert!(matches!(err, DbError::Corrupt(_)) && err.to_string().contains("LITBOARD_DB_CORRUPT"));
        drop(reopened);
        let check = Connection::open(dir.join("litboard.sqlite")).expect("check intact");
        let total: i64 = check.query_row(
            "SELECT (SELECT COUNT(*) FROM papers)+(SELECT COUNT(*) FROM notes)+(SELECT COUNT(*) FROM saved_searches)",
            [], |r| r.get(0),
        ).expect("count");
        assert_eq!(total, 1, "严禁静默清空坏行");
        drop(check);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn truncated_and_garbage_sqlite_files_fail_closed_without_wiping() {
    let dir_trunc = iso_dir("truncated");
    drop(LibraryDb::open(&dir_trunc).expect("init"));
    let file = dir_trunc.join("litboard.sqlite");
    let orig = fs::read(&file).expect("read");
    fs::write(&file, &orig[..orig.len().min(512)]).expect("truncate");
    let err = LibraryDb::open(&dir_trunc).err().expect("truncated must fail");
    assert!(matches!(err, DbError::Corrupt(_)) && err.to_string().contains("LITBOARD_DB_CORRUPT"));
    assert_eq!(fs::metadata(&file).expect("meta").len(), 512, "严禁清空或覆盖损坏库");

    let dir_bin = iso_dir("garbage");
    let garbage = b"NOT_A_SQLITE_DATABASE_HEADER_AT_ALL_0123456789";
    fs::write(dir_bin.join("litboard.sqlite"), garbage).expect("write garbage");
    let err2 = LibraryDb::open(&dir_bin).err().expect("garbage must fail");
    assert!(err2.to_string().contains("LITBOARD_DB_CORRUPT"));
    assert_eq!(fs::read(dir_bin.join("litboard.sqlite")).expect("preserved"), garbage);
    let _ = (fs::remove_dir_all(&dir_trunc), fs::remove_dir_all(&dir_bin));
}
