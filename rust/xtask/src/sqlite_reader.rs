//! 只读解析 LitBoard 旧版（v1–v8）SQLite 数据库并生成 `WorkspaceSnapshot`。

use crate::legacy_normalize::finalize_workspace;
use litboard_protocol::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    WorkspaceSnapshot,
};
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

/// SQLite 快照读取错误（遵循 fail-closed，绝不静默丢弃损坏行）。
#[derive(Debug)]
pub enum SnapshotError {
    /// SQLite 打开或查询错误。
    Sqlite(rusqlite::Error),
    /// `papers.data` 或 `notes.data` JSON 损坏。
    CorruptJson {
        /// 损坏数据所在表名。
        table: &'static str,
        /// 损坏记录的主键 ID。
        id: String,
        /// JSON 解析错误信息。
        reason: String,
    },
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(err) => write!(f, "sqlite error: {err}"),
            Self::CorruptJson { table, id, reason } => {
                write!(f, "LITBOARD_DB_CORRUPT: {table}.data 无法解析（id={id}）：{reason}")
            }
        }
    }
}

impl std::error::Error for SnapshotError {}

impl From<rusqlite::Error> for SnapshotError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sqlite(value)
    }
}

/// 检查 SQLite 中是否存在指定数据表。
fn has_table(conn: &Connection, name: &str) -> Result<bool, SnapshotError> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
            [name],
            |row| row.get(0),
        )
        .ok();
    Ok(found.is_some())
}

/// 检查指定表是否包含目标列（兼容 v1–v8 历史列差异）。
fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, SnapshotError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for name in names {
        if name? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 读取 `papers` 表，遇到无法解析的 JSON 立即失败关闭。
fn read_papers(conn: &Connection) -> Result<Vec<PaperSnapshot>, SnapshotError> {
    let mut stmt = conn.prepare("SELECT id, data FROM papers")?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    let mut papers = Vec::new();
    for item in rows {
        let (id, raw) = item?;
        let paper: PaperSnapshot = serde_json::from_str(&raw).map_err(|err| SnapshotError::CorruptJson {
            table: "papers", id, reason: err.to_string(),
        })?;
        papers.push(paper);
    }
    Ok(papers)
}

/// 读取 `notes` 表（v1–v3 无此表时返回空列表，JSON 损坏立即失败关闭）。
fn read_notes(conn: &Connection) -> Result<Vec<NoteSnapshot>, SnapshotError> {
    if !has_table(conn, "notes")? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare("SELECT id, data FROM notes")?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    let mut notes = Vec::new();
    for item in rows {
        let (id, raw) = item?;
        let note: NoteSnapshot = serde_json::from_str(&raw).map_err(|err| SnapshotError::CorruptJson {
            table: "notes", id, reason: err.to_string(),
        })?;
        notes.push(note);
    }
    Ok(notes)
}

/// 读取 `folders` 表。
fn read_folders(conn: &Connection) -> Result<Vec<FolderSnapshot>, SnapshotError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, parent_id, sort_index, updated_at, deleted_at FROM folders",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(FolderSnapshot {
            id: row.get(0)?,
            name: row.get(1)?,
            parent_id: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
            sort_index: row.get::<_, Option<i64>>(3)?.unwrap_or(0),
            updated_at: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
            deleted_at: row.get(5)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(SnapshotError::from)
}

/// 读取 `saved_searches` 表（兼容 v1 缺少时间戳列的情况）。
fn read_saved_searches(conn: &Connection) -> Result<Vec<SavedSearchSnapshot>, SnapshotError> {
    let has_ts = has_column(conn, "saved_searches", "updated_at")?;
    let sql = if has_ts {
        "SELECT id, name, query, ast, sort_index, updated_at, deleted_at FROM saved_searches ORDER BY sort_index"
    } else {
        "SELECT id, name, query, ast, sort_index, NULL, NULL FROM saved_searches ORDER BY sort_index"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |row| {
        Ok(SavedSearchSnapshot {
            id: row.get(0)?,
            name: row.get(1)?,
            query: row.get(2)?,
            ast: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
            sort_index: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
            updated_at: row.get::<_, Option<i64>>(5)?.unwrap_or(0),
            deleted_at: row.get(6)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(SnapshotError::from)
}

/// 读取 `tag_colors` 表（兼容 v1 缺少时间戳列的情况）。
fn read_tag_color_records(conn: &Connection) -> Result<Vec<TagColorRecordSnapshot>, SnapshotError> {
    let has_ts = has_column(conn, "tag_colors", "updated_at")?;
    let sql = if has_ts {
        "SELECT tag, color, updated_at, deleted_at FROM tag_colors"
    } else {
        "SELECT tag, color, NULL, NULL FROM tag_colors"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |row| {
        Ok(TagColorRecordSnapshot {
            tag: row.get(0)?,
            color: row.get(1)?,
            updated_at: row.get::<_, Option<i64>>(2)?.unwrap_or(0),
            deleted_at: row.get(3)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(SnapshotError::from)
}

/// 从已有 SQLite 连接读取并生成归一化后的 `WorkspaceSnapshot`。
pub fn read_workspace_snapshot(conn: &Connection) -> Result<WorkspaceSnapshot, SnapshotError> {
    let raw = WorkspaceSnapshot {
        papers: read_papers(conn)?,
        notes: read_notes(conn)?,
        folders: read_folders(conn)?,
        saved_searches: read_saved_searches(conn)?,
        tag_colors: BTreeMap::new(),
        tag_color_records: read_tag_color_records(conn)?,
    };
    Ok(finalize_workspace(raw))
}

/// 以只读方式打开磁盘上的 LitBoard SQLite 文件并读取快照。
pub fn read_sqlite_file(path: &Path) -> Result<WorkspaceSnapshot, SnapshotError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    read_workspace_snapshot(&conn)
}
