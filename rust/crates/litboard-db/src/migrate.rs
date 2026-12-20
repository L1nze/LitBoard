//! LitBoard SQLite 架构迁移（v1 → v8，v4+ 迁移前自动归档 WAL 并生成 `.pre-vN.bak`）。

use flate2::Compression;
use flate2::write::GzEncoder;
use rusqlite::Connection;
use std::fs;
use std::io::Write;
use std::path::Path;

/// 当前主库 schema 版本（对齐 `electron/db.js::DB_VERSION`）。
pub const DB_VERSION: i64 = 8;

/// 查询指定表是否包含某列。
pub(crate) fn has_column(conn: &Connection, table: &str, col: &str) -> Result<bool, rusqlite::Error> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    for name in rows {
        if name? == col {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 查询指定表是否存在。
pub(crate) fn has_table(conn: &Connection, name: &str) -> Result<bool, rusqlite::Error> {
    let found: Option<i64> = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1", [name], |r| r.get(0))
        .ok();
    Ok(found.is_some())
}

/// 在 v4+ 迁移前归档 WAL 并复制一次 `.pre-vN.bak`（若已存在则保留原件）。
fn backup_before_migration(conn: &Connection, db_path: &Path, version: i64, suffix: &str) -> Result<(), String> {
    if version < 1 {
        return Ok(());
    }
    let bak = Path::new(&format!("{}{}", db_path.display(), suffix)).to_path_buf();
    if bak.exists() {
        return Ok(());
    }
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").map_err(|e| e.to_string())?;
    fs::copy(db_path, &bak).map_err(|e| format!("pre-migration backup failed: {e}"))?;
    Ok(())
}

/// 执行 v1 → v8 全量幂等迁移链。
pub fn migrate_schema(conn: &Connection, db_path: &Path) -> Result<(), String> {
    let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if ver < 1 {
        create_v1_schema(conn).map_err(|e| e.to_string())?;
    }
    if ver < 3 {
        migrate_to_v3(conn).map_err(|e| e.to_string())?;
    }
    if ver < 4 {
        backup_before_migration(conn, db_path, ver, ".pre-v4.bak")?;
        migrate_to_v4(conn).map_err(|e| e.to_string())?;
    }
    if ver < 5 {
        backup_before_migration(conn, db_path, ver, ".pre-v5.bak")?;
        migrate_to_v5(conn).map_err(|e| e.to_string())?;
    }
    if ver < 6 {
        backup_before_migration(conn, db_path, ver, ".pre-v6.bak")?;
        migrate_to_v6(conn)?;
    }
    if ver < 7 {
        backup_before_migration(conn, db_path, ver, ".pre-v7.bak")?;
        if has_table(conn, "paper_vec").map_err(|e| e.to_string())? {
            conn.execute_batch("DROP TABLE paper_vec").map_err(|e| e.to_string())?;
        }
    }
    if ver < 8 {
        backup_before_migration(conn, db_path, ver, ".pre-v8.bak")?;
        if !has_column(conn, "pdf_text", "has_cjk").map_err(|e| e.to_string())? {
            conn.execute_batch("ALTER TABLE pdf_text ADD COLUMN has_cjk INTEGER").map_err(|e| e.to_string())?;
        }
    }
    conn.execute_batch(&format!("PRAGMA user_version = {DB_VERSION}")).map_err(|e| e.to_string())?;
    Ok(())
}

/// 建 v1 初始表结构。
fn create_v1_schema(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS papers(
            id TEXT PRIMARY KEY, citekey TEXT, entry_type TEXT, title TEXT, year INTEGER,
            venue TEXT, doi TEXT, citations INTEGER, rating INTEGER, status TEXT,
            added_at INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL, data TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_papers_doi ON papers(doi);
        CREATE INDEX IF NOT EXISTS idx_papers_deleted ON papers(deleted_at);
        CREATE TABLE IF NOT EXISTS authors(paper_id TEXT NOT NULL, ord INTEGER NOT NULL, name TEXT NOT NULL, PRIMARY KEY(paper_id, ord));
        CREATE INDEX IF NOT EXISTS idx_authors_name ON authors(name);
        CREATE TABLE IF NOT EXISTS tags(paper_id TEXT NOT NULL, tag TEXT NOT NULL, PRIMARY KEY(paper_id, tag));
        CREATE INDEX IF NOT EXISTS idx_tags_tag ON tags(tag);
        CREATE TABLE IF NOT EXISTS tag_colors(tag TEXT PRIMARY KEY, color TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT, sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS folder_items(paper_id TEXT NOT NULL, folder_id TEXT NOT NULL, PRIMARY KEY(paper_id, folder_id));
        CREATE INDEX IF NOT EXISTS idx_folder_items_folder ON folder_items(folder_id);
        CREATE TABLE IF NOT EXISTS attachments(id TEXT PRIMARY KEY, paper_id TEXT NOT NULL, kind TEXT, file_name TEXT, path TEXT, fingerprint TEXT, cloud_name TEXT, sync_signature TEXT, added_at INTEGER);
        CREATE INDEX IF NOT EXISTS idx_attachments_paper ON attachments(paper_id);
        CREATE TABLE IF NOT EXISTS annotations(id TEXT PRIMARY KEY, paper_id TEXT NOT NULL, type TEXT, color TEXT, page_index INTEGER, created_at INTEGER, updated_at INTEGER);
        CREATE INDEX IF NOT EXISTS idx_annotations_paper ON annotations(paper_id);
        CREATE TABLE IF NOT EXISTS saved_searches(id TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL, ast TEXT NOT NULL DEFAULT '', sort_index INTEGER);
        CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT);
        CREATE TABLE IF NOT EXISTS pdf_text(paper_id TEXT PRIMARY KEY, fingerprint TEXT, method TEXT, pages TEXT, updated_at INTEGER);
        CREATE VIRTUAL TABLE IF NOT EXISTS pdf_fts USING fts5(paper_id UNINDEXED, page UNINDEXED, text, tokenize='trigram');",
    )
}

/// v1 → v3：联合主键化 `attachments`/`annotations` 并补时间戳列。
fn migrate_to_v3(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "BEGIN;
        CREATE TABLE attachments_v3(paper_id TEXT NOT NULL, id TEXT NOT NULL, kind TEXT, file_name TEXT, path TEXT, fingerprint TEXT, cloud_name TEXT, sync_signature TEXT, added_at INTEGER, PRIMARY KEY(paper_id, id));
        INSERT INTO attachments_v3 SELECT paper_id, id, kind, file_name, path, fingerprint, cloud_name, sync_signature, added_at FROM attachments;
        DROP TABLE attachments; ALTER TABLE attachments_v3 RENAME TO attachments;
        CREATE INDEX idx_attachments_paper ON attachments(paper_id);
        CREATE TABLE annotations_v3(paper_id TEXT NOT NULL, id TEXT NOT NULL, type TEXT, color TEXT, page_index INTEGER, created_at INTEGER, updated_at INTEGER, PRIMARY KEY(paper_id, id));
        INSERT INTO annotations_v3 SELECT paper_id, id, type, color, page_index, created_at, updated_at FROM annotations;
        DROP TABLE annotations; ALTER TABLE annotations_v3 RENAME TO annotations;
        CREATE INDEX idx_annotations_paper ON annotations(paper_id);
        ALTER TABLE saved_searches ADD COLUMN updated_at INTEGER;
        ALTER TABLE saved_searches ADD COLUMN deleted_at INTEGER;
        ALTER TABLE tag_colors ADD COLUMN updated_at INTEGER;
        ALTER TABLE tag_colors ADD COLUMN deleted_at INTEGER;
        COMMIT;",
    )
}

/// v3 → v4：新增独立 `notes` 表与 `annotations.attachment_id`。
fn migrate_to_v4(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "BEGIN;
        CREATE TABLE IF NOT EXISTS notes(id TEXT PRIMARY KEY, paper_id TEXT NOT NULL DEFAULT '', title TEXT NOT NULL DEFAULT '', format TEXT NOT NULL DEFAULT 'markdown', created_at INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL, data TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_notes_paper ON notes(paper_id);
        CREATE INDEX IF NOT EXISTS idx_notes_deleted ON notes(deleted_at);
        ALTER TABLE annotations ADD COLUMN attachment_id TEXT NOT NULL DEFAULT '';
        COMMIT;",
    )
}

/// v4 → v5：补来源元数据列并按 `(paper_id, attachment_id)` 隔离全文表。
fn migrate_to_v5(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch("BEGIN;")?;
    for (tbl, col, def) in [
        ("saved_searches", "ast", "TEXT NOT NULL DEFAULT ''"),
        ("attachments", "source_library_id", "TEXT NOT NULL DEFAULT ''"),
        ("annotations", "source_library_id", "TEXT NOT NULL DEFAULT ''"),
        ("annotations", "zotero_key", "TEXT NOT NULL DEFAULT ''"),
        ("annotations", "source_status", "TEXT NOT NULL DEFAULT ''"),
        ("notes", "source_library_id", "TEXT NOT NULL DEFAULT ''"),
        ("notes", "source_html", "TEXT NOT NULL DEFAULT ''"),
        ("notes", "source_meta", "TEXT NOT NULL DEFAULT '{}'"),
    ] {
        if !has_column(conn, tbl, col)? {
            conn.execute_batch(&format!("ALTER TABLE {tbl} ADD COLUMN {col} {def};"))?;
        }
    }
    conn.execute_batch(
        "CREATE TABLE pdf_text_v5(paper_id TEXT NOT NULL, attachment_id TEXT NOT NULL DEFAULT '', fingerprint TEXT, method TEXT, pages TEXT, updated_at INTEGER, PRIMARY KEY(paper_id, attachment_id));
        INSERT INTO pdf_text_v5 SELECT paper_id, '', fingerprint, method, pages, updated_at FROM pdf_text;
        DROP TABLE pdf_text; ALTER TABLE pdf_text_v5 RENAME TO pdf_text;
        CREATE INDEX idx_pdf_text_paper ON pdf_text(paper_id);
        CREATE VIRTUAL TABLE pdf_fts_v5 USING fts5(paper_id UNINDEXED, attachment_id UNINDEXED, page UNINDEXED, text, tokenize='trigram');
        INSERT INTO pdf_fts_v5(paper_id, attachment_id, page, text) SELECT paper_id, '', page, text FROM pdf_fts;
        DROP TABLE pdf_fts; ALTER TABLE pdf_fts_v5 RENAME TO pdf_fts;
        COMMIT;",
    )
}

/// v5 → v6：将 `pdf_text.pages` 压缩为 gzip(level 1) BLOB。
fn migrate_to_v6(conn: &Connection) -> Result<(), String> {
    if !has_table(conn, "pdf_text").map_err(|e| e.to_string())? {
        return Ok(());
    }
    conn.execute_batch("BEGIN; CREATE TABLE pdf_text_v6(paper_id TEXT NOT NULL, attachment_id TEXT NOT NULL DEFAULT '', fingerprint TEXT, method TEXT, pages BLOB, updated_at INTEGER, PRIMARY KEY(paper_id, attachment_id));")
        .map_err(|e| e.to_string())?;
    let rows: Vec<(String, String, String, String, rusqlite::types::Value, Option<i64>)> = {
        let mut stmt = conn.prepare("SELECT paper_id, attachment_id, fingerprint, method, pages, updated_at FROM pdf_text").map_err(|e| e.to_string())?;
        let mapped = stmt.query_map([], |r| Ok((
            r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, Option<String>>(2)?.unwrap_or_default(), r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            r.get(4)?, r.get(5)?,
        ))).map_err(|e| e.to_string())?;
        mapped.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    let mut insert = conn.prepare("INSERT INTO pdf_text_v6 VALUES(?, ?, ?, ?, ?, ?)").map_err(|e| e.to_string())?;
    for (pid, aid, fp, method, pages_val, ts) in rows {
        let blob = match pages_val {
            rusqlite::types::Value::Blob(b) => b,
            rusqlite::types::Value::Text(s) => gzip_bytes(s.as_bytes())?,
            _ => gzip_bytes(b"")?,
        };
        insert.execute(rusqlite::params![pid, aid, fp, method, blob, ts]).map_err(|e| e.to_string())?;
    }
    drop(insert);
    conn.execute_batch("DROP TABLE pdf_text; ALTER TABLE pdf_text_v6 RENAME TO pdf_text; CREATE INDEX idx_pdf_text_paper ON pdf_text(paper_id); COMMIT;")
        .map_err(|e| e.to_string())
}

/// 将原始字节用 gzip level 1 压缩。
pub(crate) fn gzip_bytes(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(raw).map_err(|e| e.to_string())?;
    enc.finish().map_err(|e| e.to_string())
}
