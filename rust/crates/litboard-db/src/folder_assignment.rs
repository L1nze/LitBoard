//! 在目录归类的写事务中复核新目录和父目录。

use crate::{DbError, SaveConflict, io, read::read_folder_by_id};
use litboard_model::FolderSnapshot;
use rusqlite::Connection;

/// 校验实际写入位置，阻止并发删除父级或创建同名目录。
pub(super) fn validate(conn: &Connection, folder: &FolderSnapshot) -> Result<(), DbError> {
    if read_folder_by_id(conn, &folder.id)?.is_some() {
        return Err(folder_conflict(&folder.id));
    }
    if !folder.parent_id.is_empty() && read_folder_by_id(conn, &folder.parent_id)?
        .is_none_or(|parent| parent.deleted_at.is_some()) {
        return Err(folder_conflict(&folder.parent_id));
    }
    let mut stmt = conn.prepare_cached(
        "SELECT name FROM folders WHERE deleted_at IS NULL AND COALESCE(parent_id, '') = ?1",
    ).map_err(io)?;
    let names = stmt.query_map([&folder.parent_id], |row| row.get::<_, String>(0)).map_err(io)?;
    let expected = folder.name.to_lowercase();
    for name in names {
        if name.map_err(io)?.to_lowercase() == expected {
            return Err(folder_conflict(&folder.id));
        }
    }
    Ok(())
}

/// 目录并发冲突使用现有错误类型。
fn folder_conflict(id: &str) -> DbError {
    DbError::Conflict(vec![SaveConflict { collection: "folders", id: id.into() }])
}
