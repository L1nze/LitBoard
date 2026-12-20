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

/// 若表缺少指定列则执行 `ALTER TABLE ADD COLUMN`。
fn add_column_if_missing(conn: &Connection, tbl: &str, col: &str, def: &str) -> Result<(), String> {
    if !has_column(conn, tbl, col).map_err(|e| e.to_string())? {
        conn.execute_batch(&format!("ALTER TABLE {tbl} ADD COLUMN {col} {def};"))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 在事务内执行迁移步骤，失败时显式回滚并透传错误。
fn run_tx<F>(conn: &Connection, step: F) -> Result<(), String>
where
    F: FnOnce(&Connection) -> Result<(), String>,
{
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    match step(conn) {
        Ok(()) => conn.execute_batch("COMMIT").map_err(|e| e.to_string()),
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

/// 写入已完成的 `PRAGMA user_version`，确保部分失败重试时跳过已完成阶段。
fn set_user_version(conn: &Connection, ver: i64) -> Result<(), String> {
    conn.execute_batch(&format!("PRAGMA user_version = {ver}")).map_err(|e| e.to_string())
}

/// 在 v4+ 迁移前归档 WAL 并复制一次 `.pre-vN.bak`（若已存在则保留原件）。
fn backup_before_migration(conn: &Connection, db_path: &Path, initial_ver: i64, suffix: &str) -> Result<(), String> {
    if initial_ver < 1 {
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

/// 执行 v1 → v8 全量幂等迁移链，每步完成后递进持久化 `user_version`。
pub fn migrate_schema(conn: &Connection, db_path: &Path) -> Result<(), String> {
    let initial_ver: i64 =
        conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if initial_ver < 1 {
        create_v1_schema(conn).map_err(|e| e.to_string())?;
        set_user_version(conn, 1)?;
    }
    if initial_ver < 3 {
        migrate_to_v3(conn)?;
        set_user_version(conn, 3)?;
    }
    if initial_ver < 4 {
        backup_before_migration(conn, db_path, initial_ver, ".pre-v4.bak")?;
        migrate_to_v4(conn)?;
        set_user_version(conn, 4)?;
    }
    if initial_ver < 5 {
        backup_before_migration(conn, db_path, initial_ver, ".pre-v5.bak")?;
        migrate_to_v5(conn)?;
        set_user_version(conn, 5)?;
    }
    migrate_v6_to_v8(conn, db_path, initial_ver)
}

/// 执行 v5 → v8 迁移阶段（压缩全文、清理旧向量表、补充 `has_cjk` 列）。
fn migrate_v6_to_v8(conn: &Connection, db_path: &Path, initial_ver: i64) -> Result<(), String> {
    if initial_ver < 6 {
        backup_before_migration(conn, db_path, initial_ver, ".pre-v6.bak")?;
        migrate_to_v6(conn)?;
        set_user_version(conn, 6)?;
    }
    if initial_ver < 7 {
        backup_before_migration(conn, db_path, initial_ver, ".pre-v7.bak")?;
        if has_table(conn, "paper_vec").map_err(|e| e.to_string())? {
            conn.execute_batch("DROP TABLE paper_vec").map_err(|e| e.to_string())?;
        }
        set_user_version(conn, 7)?;
    }
    if initial_ver < 8 {
        backup_before_migration(conn, db_path, initial_ver, ".pre-v8.bak")?;
        add_column_if_missing(conn, "pdf_text", "has_cjk", "INTEGER")?;
        set_user_version(conn, DB_VERSION)?;
    }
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

/// v1/v2 → v3：联合主键化 `attachments`/`annotations` 并幂等补时间戳列。
fn migrate_to_v3(conn: &Connection) -> Result<(), String> {
    run_tx(conn, |c| {
        c.execute_batch(
            "CREATE TABLE attachments_v3(paper_id TEXT NOT NULL, id TEXT NOT NULL, kind TEXT, file_name TEXT, path TEXT, fingerprint TEXT, cloud_name TEXT, sync_signature TEXT, added_at INTEGER, PRIMARY KEY(paper_id, id));
            INSERT OR REPLACE INTO attachments_v3 SELECT paper_id, id, kind, file_name, path, fingerprint, cloud_name, sync_signature, added_at FROM attachments;
            DROP TABLE attachments; ALTER TABLE attachments_v3 RENAME TO attachments;
            CREATE INDEX idx_attachments_paper ON attachments(paper_id);
            CREATE TABLE annotations_v3(paper_id TEXT NOT NULL, id TEXT NOT NULL, type TEXT, color TEXT, page_index INTEGER, created_at INTEGER, updated_at INTEGER, PRIMARY KEY(paper_id, id));
            INSERT OR REPLACE INTO annotations_v3 SELECT paper_id, id, type, color, page_index, created_at, updated_at FROM annotations;
            DROP TABLE annotations; ALTER TABLE annotations_v3 RENAME TO annotations;
            CREATE INDEX idx_annotations_paper ON annotations(paper_id);",
        ).map_err(|e| e.to_string())?;
        add_column_if_missing(c, "saved_searches", "updated_at", "INTEGER")?;
        add_column_if_missing(c, "saved_searches", "deleted_at", "INTEGER")?;
        add_column_if_missing(c, "tag_colors", "updated_at", "INTEGER")?;
        add_column_if_missing(c, "tag_colors", "deleted_at", "INTEGER")
    })
}

/// v3 → v4：新增独立 `notes` 表并幂等补充 `annotations.attachment_id`。
fn migrate_to_v4(conn: &Connection) -> Result<(), String> {
    run_tx(conn, |c| {
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS notes(id TEXT PRIMARY KEY, paper_id TEXT NOT NULL DEFAULT '', title TEXT NOT NULL DEFAULT '', format TEXT NOT NULL DEFAULT 'markdown', created_at INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL, data TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS idx_notes_paper ON notes(paper_id);
            CREATE INDEX IF NOT EXISTS idx_notes_deleted ON notes(deleted_at);",
        ).map_err(|e| e.to_string())?;
        add_column_if_missing(c, "annotations", "attachment_id", "TEXT NOT NULL DEFAULT ''")
    })
}

/// v4 → v5：补来源元数据列并按 `(paper_id, attachment_id)` 隔离全文表。
fn migrate_to_v5(conn: &Connection) -> Result<(), String> {
    run_tx(conn, |c| {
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
            add_column_if_missing(c, tbl, col, def)?;
        }
        rebuild_pdf_tables_v5(c)
    })
}

/// 重建 v5 `pdf_text` 与 `pdf_fts`（若旧表已含 `attachment_id` 则原样保留）。
fn rebuild_pdf_tables_v5(c: &Connection) -> Result<(), String> {
    let text_att = if has_column(c, "pdf_text", "attachment_id").map_err(|e| e.to_string())? {
        "COALESCE(attachment_id, '')"
    } else {
        "''"
    };
    let fts_att = if has_column(c, "pdf_fts", "attachment_id").map_err(|e| e.to_string())? {
        "COALESCE(attachment_id, '')"
    } else {
        "''"
    };
    let sql = format!(
        "CREATE TABLE pdf_text_v5(paper_id TEXT NOT NULL, attachment_id TEXT NOT NULL DEFAULT '', fingerprint TEXT, method TEXT, pages TEXT, updated_at INTEGER, PRIMARY KEY(paper_id, attachment_id));
         INSERT OR REPLACE INTO pdf_text_v5 SELECT paper_id, {text_att}, fingerprint, method, pages, updated_at FROM pdf_text;
         DROP TABLE pdf_text; ALTER TABLE pdf_text_v5 RENAME TO pdf_text;
         CREATE INDEX idx_pdf_text_paper ON pdf_text(paper_id);
         CREATE VIRTUAL TABLE pdf_fts_v5 USING fts5(paper_id UNINDEXED, attachment_id UNINDEXED, page UNINDEXED, text, tokenize='trigram');
         INSERT INTO pdf_fts_v5(paper_id, attachment_id, page, text) SELECT paper_id, {fts_att}, page, text FROM pdf_fts;
         DROP TABLE pdf_fts; ALTER TABLE pdf_fts_v5 RENAME TO pdf_fts;"
    );
    c.execute_batch(&sql).map_err(|e| e.to_string())
}

/// v5 → v6：将 `pdf_text.pages` 压缩为 gzip(level 1) BLOB（空/NULL 归一为 `[]`）。
fn migrate_to_v6(conn: &Connection) -> Result<(), String> {
    if !has_table(conn, "pdf_text").map_err(|e| e.to_string())? {
        return Ok(());
    }
    run_tx(conn, |c| {
        c.execute_batch("CREATE TABLE pdf_text_v6(paper_id TEXT NOT NULL, attachment_id TEXT NOT NULL DEFAULT '', fingerprint TEXT, method TEXT, pages BLOB, updated_at INTEGER, PRIMARY KEY(paper_id, attachment_id));")
            .map_err(|e| e.to_string())?;
        let rows = read_pdf_text_v5_rows(c)?;
        let mut insert = c
            .prepare("INSERT INTO pdf_text_v6 VALUES(?, ?, ?, ?, ?, ?)")
            .map_err(|e| e.to_string())?;
        for (pid, aid, fp, method, pages_val, ts) in rows {
            let blob = encode_pages_for_v6(pages_val)?;
            insert.execute(rusqlite::params![pid, aid, fp, method, blob, ts]).map_err(|e| e.to_string())?;
        }
        drop(insert);
        c.execute_batch("DROP TABLE pdf_text; ALTER TABLE pdf_text_v6 RENAME TO pdf_text; CREATE INDEX idx_pdf_text_paper ON pdf_text(paper_id);")
            .map_err(|e| e.to_string())
    })
}

/// v5 `pdf_text` 迁移暂存行类型。
type PdfTextV5Row = (String, String, String, String, rusqlite::types::Value, Option<i64>);

/// 读取 v5 `pdf_text` 全量行供压缩迁移使用。
fn read_pdf_text_v5_rows(c: &Connection) -> Result<Vec<PdfTextV5Row>, String> {
    let mut stmt = c
        .prepare("SELECT paper_id, attachment_id, fingerprint, method, pages, updated_at FROM pdf_text")
        .map_err(|e| e.to_string())?;
    let mapped = stmt
        .query_map([], |r| Ok((
            r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, Option<String>>(2)?.unwrap_or_default(), r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            r.get(4)?, r.get(5)?,
        )))
        .map_err(|e| e.to_string())?;
    mapped.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// 将单行 `pages` 值转为 gzip(level 1) 字节串。
fn encode_pages_for_v6(val: rusqlite::types::Value) -> Result<Vec<u8>, String> {
    match val {
        rusqlite::types::Value::Blob(b) if !b.is_empty() => Ok(b),
        rusqlite::types::Value::Text(s) if !s.trim().is_empty() => gzip_bytes(s.as_bytes()),
        _ => gzip_bytes(b"[]"),
    }
}

/// 将原始字节用 gzip level 1 压缩。
pub(crate) fn gzip_bytes(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(raw).map_err(|e| e.to_string())?;
    enc.finish().map_err(|e| e.to_string())
}
