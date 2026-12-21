//! SQLite 工作区实体只读查询、单实体按需读取与 `quick_check` 健康探针。

use crate::DbError;
use crate::migrate::has_table;
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
const FULL_QUICK_CHECK_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// 只读健康探针：校验 SQLite 页头与文件完整性；小库全表 `quick_check`，大库免扫描海量全文页。
pub fn quick_check_healthy(file: &Path) -> bool {
    let Some(file_len) = sqlite_header_healthy(file) else {
        return false;
    };
    let Ok(probe) = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return false;
    };
    let _ = probe.busy_timeout(Duration::from_millis(5000));
    if probe.query_row("PRAGMA schema_version", [], |r| r.get::<_, i64>(0)).is_err()
        || probe.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_err()
    {
        return false;
    }
    if file_len <= FULL_QUICK_CHECK_MAX_BYTES {
        return pragma_quick_check_ok(&probe, "PRAGMA quick_check");
    }
    check_core_tables_integrity(&probe)
}

/// 校验 SQLite 100 字节魔数页头、页大小对齐与页数下界，阻止截断/垃圾文件。
fn sqlite_header_healthy(file: &Path) -> Option<u64> {
    let mut f = File::open(file).ok()?;
    let len = f.metadata().ok()?.len();
    if len == 0 {
        return Some(0);
    }
    if len < 100 {
        return None;
    }
    let mut hdr = [0u8; 100];
    f.read_exact(&mut hdr).ok()?;
    if &hdr[..16] != SQLITE_MAGIC {
        return None;
    }
    let raw_ps = u16::from_be_bytes([hdr[16], hdr[17]]);
    let ps = if raw_ps == 1 { 65_536u64 } else { u64::from(raw_ps) };
    let pages = u64::from(u32::from_be_bytes([hdr[28], hdr[29], hdr[30], hdr[31]]));
    if ps < 512 || !ps.is_power_of_two() || len < ps || !len.is_multiple_of(ps) {
        return None;
    }
    if pages > 0 && len < pages.saturating_mul(ps) {
        return None;
    }
    Some(len)
}

/// 针对大库仅校验核心元数据表 B-Tree 完整性，跳过数十 MB `pdf_text`/`pdf_fts` 页面扫描。
fn check_core_tables_integrity(probe: &Connection) -> bool {
    for tbl in ["papers", "notes", "folders"] {
        if has_table(probe, tbl).unwrap_or(false)
            && !pragma_quick_check_ok(probe, &format!("PRAGMA quick_check({tbl})"))
        {
            return false;
        }
    }
    true
}

/// 执行单条 `PRAGMA quick_check` 语句并确认首行返回 `"ok"`。
fn pragma_quick_check_ok(probe: &Connection, sql: &str) -> bool {
    probe.query_row(sql, [], |r| r.get::<_, String>(0)).is_ok_and(|s| s == "ok")
}

/// 读取 SQLite `PRAGMA data_version`（跨连接写入时自动递增）。
pub(crate) fn read_data_version(conn: &Connection) -> Result<i64, DbError> {
    conn.query_row("PRAGMA data_version", [], |r| r.get(0))
        .map_err(|e| DbError::Io(e.to_string()))
}

/// 校验非空 `saved_searches.ast` 为合法 JSON，损坏时 fail-closed。
fn validate_saved_search_ast(id: &str, ast: &str) -> Result<(), DbError> {
    if ast.trim().is_empty() {
        return Ok(());
    }
    serde_json::from_str::<Value>(ast)
        .map(|_| ())
        .map_err(|e| DbError::Corrupt(format!("saved_searches.ast 无法解析（id={id}）：{e}")))
}

/// 读取全部文献 JSON 行，任一行损坏即 fail-closed 报错。
pub(crate) fn read_papers(conn: &Connection) -> Result<Vec<PaperSnapshot>, DbError> {
    let mut stmt = conn.prepare("SELECT id, data FROM papers").map_err(|e| DbError::Io(e.to_string()))?;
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
    let mut stmt = conn.prepare("SELECT id, data FROM notes").map_err(|e| DbError::Io(e.to_string()))?;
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
        .query_map([], map_folder_row)
        .map_err(|e| DbError::Io(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| DbError::Io(e.to_string()))
}

/// 读取智能检索表全部记录（按 `sort_index` 排序，非空 `ast` 坏 JSON 严格 fail-closed）。
pub(crate) fn read_saved_searches(conn: &Connection) -> Result<Vec<SavedSearchSnapshot>, DbError> {
    let mut stmt = conn
        .prepare("SELECT id, name, query, ast, sort_index, updated_at, deleted_at FROM saved_searches ORDER BY sort_index")
        .map_err(|e| DbError::Io(e.to_string()))?;
    let rows = stmt
        .query_map([], map_saved_search_row)
        .map_err(|e| DbError::Io(e.to_string()))?;
    let mut out = Vec::new();
    for item in rows {
        let s = item.map_err(|e| DbError::Io(e.to_string()))?;
        validate_saved_search_ast(&s.id, &s.ast)?;
        out.push(s);
    }
    Ok(out)
}

/// 读取标签颜色记录表。
pub(crate) fn read_tag_colors(conn: &Connection) -> Result<Vec<TagColorRecordSnapshot>, DbError> {
    let mut stmt = conn
        .prepare("SELECT tag, color, updated_at, deleted_at FROM tag_colors")
        .map_err(|e| DbError::Io(e.to_string()))?;
    let rows = stmt
        .query_map([], map_tag_color_row)
        .map_err(|e| DbError::Io(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| DbError::Io(e.to_string()))
}

/// 按 ID 读取单篇文献（用于增量 delta 跨连接冲突校验）。
pub(crate) fn read_paper_by_id(conn: &Connection, id: &str) -> Result<Option<PaperSnapshot>, DbError> {
    let raw: Option<String> = conn
        .prepare_cached("SELECT data FROM papers WHERE id = ?1")
        .map_err(|e| DbError::Io(e.to_string()))?
        .query_row([id], |r| r.get(0))
        .optional()
        .map_err(|e| DbError::Io(e.to_string()))?;
    raw.map(|s| {
        serde_json::from_str(&s)
            .map_err(|e| DbError::Corrupt(format!("papers.data 无法解析（id={id}）：{e}")))
    })
    .transpose()
}

/// 按 ID 读取单条笔记（用于增量 delta 跨连接冲突校验）。
pub(crate) fn read_note_by_id(conn: &Connection, id: &str) -> Result<Option<NoteSnapshot>, DbError> {
    let raw: Option<String> = conn
        .prepare_cached("SELECT data FROM notes WHERE id = ?1")
        .map_err(|e| DbError::Io(e.to_string()))?
        .query_row([id], |r| r.get(0))
        .optional()
        .map_err(|e| DbError::Io(e.to_string()))?;
    raw.map(|s| {
        serde_json::from_str(&s)
            .map_err(|e| DbError::Corrupt(format!("notes.data 无法解析（id={id}）：{e}")))
    })
    .transpose()
}

/// 按 ID 读取单个文件夹。
pub(crate) fn read_folder_by_id(conn: &Connection, id: &str) -> Result<Option<FolderSnapshot>, DbError> {
    conn.prepare_cached("SELECT id, name, parent_id, sort_index, updated_at, deleted_at FROM folders WHERE id = ?1")
        .map_err(|e| DbError::Io(e.to_string()))?
        .query_row([id], map_folder_row)
        .optional()
        .map_err(|e| DbError::Io(e.to_string()))
}

/// 按 ID 读取单条智能检索并校验 `ast` JSON。
pub(crate) fn read_saved_search_by_id(conn: &Connection, id: &str) -> Result<Option<SavedSearchSnapshot>, DbError> {
    let item = conn
        .prepare_cached("SELECT id, name, query, ast, sort_index, updated_at, deleted_at FROM saved_searches WHERE id = ?1")
        .map_err(|e| DbError::Io(e.to_string()))?
        .query_row([id], map_saved_search_row)
        .optional()
        .map_err(|e| DbError::Io(e.to_string()))?;
    if let Some(ref s) = item {
        validate_saved_search_ast(&s.id, &s.ast)?;
    }
    Ok(item)
}

/// 按标签名读取单条标签颜色记录。
pub(crate) fn read_tag_color_by_tag(conn: &Connection, tag: &str) -> Result<Option<TagColorRecordSnapshot>, DbError> {
    conn.prepare_cached("SELECT tag, color, updated_at, deleted_at FROM tag_colors WHERE tag = ?1")
        .map_err(|e| DbError::Io(e.to_string()))?
        .query_row([tag], map_tag_color_row)
        .optional()
        .map_err(|e| DbError::Io(e.to_string()))
}

/// 映射 `folders` 表行。
fn map_folder_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<FolderSnapshot> {
    Ok(FolderSnapshot {
        id: r.get(0)?,
        name: r.get(1)?,
        parent_id: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        sort_index: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
        updated_at: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
        deleted_at: r.get(5)?,
    })
}

/// 映射 `saved_searches` 表行。
fn map_saved_search_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SavedSearchSnapshot> {
    Ok(SavedSearchSnapshot {
        id: r.get(0)?,
        name: r.get(1)?,
        query: r.get(2)?,
        ast: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
        sort_index: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
        updated_at: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
        deleted_at: r.get(6)?,
    })
}

/// 映射 `tag_colors` 表行。
fn map_tag_color_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TagColorRecordSnapshot> {
    Ok(TagColorRecordSnapshot {
        tag: r.get(0)?,
        color: r.get(1)?,
        updated_at: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
        deleted_at: r.get(3)?,
    })
}
