//! 调研库 `research.db` 与独立向量库 `vec.db` 的 SQLite Schema 初始化与版本迁移。

use crate::error::ResearchError;
use rusqlite::Connection;

/// 当前调研库 Schema 版本（对齐 Electron `RESEARCH_DB_VERSION = 6`）。
pub const RESEARCH_DB_VERSION: i32 = 6;

const WORKS_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS works(
    id TEXT PRIMARY KEY,
    doi TEXT DEFAULT '',
    title TEXT NOT NULL DEFAULT '',
    title_norm TEXT DEFAULT '',
    year INTEGER,
    pubdate TEXT DEFAULT '',
    type TEXT DEFAULT '',
    source_id TEXT DEFAULT '',
    source_name TEXT DEFAULT '',
    abstract TEXT DEFAULT '',
    snippet TEXT DEFAULT '',
    page_url TEXT DEFAULT '',
    lang TEXT DEFAULT '',
    cited_by INTEGER DEFAULT 0,
    is_oa INTEGER DEFAULT 0,
    oa_url TEXT DEFAULT '',
    authors_json TEXT DEFAULT '[]',
    refs_json TEXT DEFAULT '[]',
    concepts_json TEXT DEFAULT '[]',
    keywords_json TEXT DEFAULT '[]',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_works_doi ON works(doi);
CREATE INDEX IF NOT EXISTS idx_works_year ON works(year);
CREATE INDEX IF NOT EXISTS idx_works_title_norm ON works(title_norm);
CREATE TABLE IF NOT EXISTS ext_ids(
    work_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY(kind, value)
);
CREATE INDEX IF NOT EXISTS idx_ext_ids_work ON ext_ids(work_id);
CREATE TABLE IF NOT EXISTS merge_log(
    old_id TEXT PRIMARY KEY,
    new_id TEXT NOT NULL,
    at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS field_provenance(
    work_id TEXT NOT NULL,
    field TEXT NOT NULL,
    source TEXT NOT NULL,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY(work_id, field)
);
CREATE TABLE IF NOT EXISTS searches(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    q TEXT DEFAULT '',
    filters_json TEXT DEFAULT '{}',
    result_count INTEGER DEFAULT 0,
    at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS works_fulltext(
    work_id TEXT PRIMARY KEY,
    content TEXT NOT NULL DEFAULT '',
    chars INTEGER NOT NULL DEFAULT 0,
    fetched_at INTEGER NOT NULL DEFAULT 0
);
CREATE VIRTUAL TABLE IF NOT EXISTS works_fts USING fts5(
    work_id UNINDEXED, title, abstract, snippet, fulltext, tokenize='trigram'
);
";

const VEC_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS vecs(
    work_id TEXT PRIMARY KEY,
    model TEXT DEFAULT '',
    dim INTEGER DEFAULT 0,
    recipe INTEGER DEFAULT 0,
    content_hash TEXT DEFAULT '',
    vec BLOB,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_vecs_model_recipe ON vecs(model, recipe);
";

/// 为 SQLite 连接应用 WAL 与忙等待策略。
pub fn apply_pragmas(conn: &Connection) -> Result<(), ResearchError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;",
    )?;
    Ok(())
}

/// 初始化或升级 `research.db` 主表与五列 FTS5 索引。
pub fn init_works_schema(conn: &Connection) -> Result<(), ResearchError> {
    apply_pragmas(conn)?;
    let version: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version < RESEARCH_DB_VERSION {
        conn.execute_batch(WORKS_SCHEMA_SQL)?;
        conn.execute_batch(&format!("PRAGMA user_version = {RESEARCH_DB_VERSION};"))?;
    }
    Ok(())
}

/// 初始化独立向量缓存库 `vec.db`。
pub fn init_vec_schema(conn: &Connection) -> Result<(), ResearchError> {
    apply_pragmas(conn)?;
    conn.execute_batch(VEC_SCHEMA_SQL)?;
    Ok(())
}
