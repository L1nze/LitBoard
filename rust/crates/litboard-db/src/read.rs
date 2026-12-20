//! SQLite 工作区实体只读查询与 `quick_check` 健康探针。

use crate::DbError;
use crate::migrate::has_table;
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// 只读探针执行 `PRAGMA quick_check`，损坏时不改动 WAL/SHM。
pub fn quick_check_healthy(file: &Path) -> bool {
    let Ok(probe) = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return false;
    };
    probe
        .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
        .is_ok_and(|s| s == "ok")
}

/// 读取 SQLite `PRAGMA data_version`（跨连接写入时自动递增）。
pub(crate) fn read_data_version(conn: &Connection) -> Result<i64, DbError> {
    conn.query_row("PRAGMA data_version", [], |r| r.get(0))
        .map_err(|e| DbError::Io(e.to_string()))
}

/// 读取全部文献 JSON 行，任一行损坏即 fail-closed 报错。
pub(crate) fn read_papers(conn: &Connection) -> Result<Vec<PaperSnapshot>, DbError> {
    let mut stmt = conn
        .prepare("SELECT id, data FROM papers")
        .map_err(|e| DbError::Io(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| DbError::Io(e.to_string()))?;
    let mut out = Vec::new();
    for item in rows {
        let (id, raw) = item.map_err(|e| DbError::Io(e.to_string()))?;
        let p: PaperSnapshot = serde_json::from_str(&raw)
            .map_err(|e| DbError::Corrupt(format!("papers.data 无法解析（id={id}）：{e}")))?;
        out.push(p);
    }
    Ok(out)
}

/// 读取全部独立笔记 JSON 行，任一行损坏即 fail-closed 报错。
pub(crate) fn read_notes(conn: &Connection) -> Result<Vec<NoteSnapshot>, DbError> {
    if !has_table(conn, "notes").map_err(|e| DbError::Io(e.to_string()))? {
        return Ok(Vec::new());
    }
    let mut stmt = conn
        .prepare("SELECT id, data FROM notes")
        .map_err(|e| DbError::Io(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| DbError::Io(e.to_string()))?;
    let mut out = Vec::new();
    for item in rows {
        let (id, raw) = item.map_err(|e| DbError::Io(e.to_string()))?;
        let n: NoteSnapshot = serde_json::from_str(&raw)
            .map_err(|e| DbError::Corrupt(format!("notes.data 无法解析（id={id}）：{e}")))?;
        out.push(n);
    }
    Ok(out)
}

/// 读取文件夹表全部记录。
pub(crate) fn read_folders(conn: &Connection) -> Result<Vec<FolderSnapshot>, DbError> {
    let mut stmt = conn
        .prepare("SELECT id, name, parent_id, sort_index, updated_at, deleted_at FROM folders")
        .map_err(|e| DbError::Io(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| {
            Ok(FolderSnapshot {
                id: r.get(0)?,
                name: r.get(1)?,
                parent_id: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                sort_index: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                updated_at: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                deleted_at: r.get(5)?,
            })
        })
        .map_err(|e| DbError::Io(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| DbError::Io(e.to_string()))
}

/// 读取智能检索表全部记录（按 `sort_index` 排序）。
pub(crate) fn read_saved_searches(conn: &Connection) -> Result<Vec<SavedSearchSnapshot>, DbError> {
    let mut stmt = conn
        .prepare("SELECT id, name, query, ast, sort_index, updated_at, deleted_at FROM saved_searches ORDER BY sort_index")
        .map_err(|e| DbError::Io(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| {
            Ok(SavedSearchSnapshot {
                id: r.get(0)?,
                name: r.get(1)?,
                query: r.get(2)?,
                ast: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                sort_index: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                updated_at: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                deleted_at: r.get(6)?,
            })
        })
        .map_err(|e| DbError::Io(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| DbError::Io(e.to_string()))
}

/// 读取标签颜色记录表。
pub(crate) fn read_tag_colors(conn: &Connection) -> Result<Vec<TagColorRecordSnapshot>, DbError> {
    let mut stmt = conn
        .prepare("SELECT tag, color, updated_at, deleted_at FROM tag_colors")
        .map_err(|e| DbError::Io(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| {
            Ok(TagColorRecordSnapshot {
                tag: r.get(0)?,
                color: r.get(1)?,
                updated_at: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                deleted_at: r.get(3)?,
            })
        })
        .map_err(|e| DbError::Io(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| DbError::Io(e.to_string()))
}
