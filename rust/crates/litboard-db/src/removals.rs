//! 仅删除本地明确移除且对端没有修改的实体。

use crate::read::{read_folder_by_id, read_note_by_id, read_paper_by_id, read_saved_search_by_id, read_tag_color_by_tag};
use crate::{DbError, SaveConflict, SaveReceipt, delete_paper_cascade};
use litboard_core::{WorkspaceSignatures, entity_signature};
use litboard_model::normalize_paper;
use rusqlite::Connection;
use std::collections::BTreeMap;

/// 实体集合名和主键。
pub type RemovedId = (&'static str, String);

/// 全量保存时仅比较本地基线，保留其他连接新增的行。
pub(crate) fn missing(base: &WorkspaceSignatures, next: &WorkspaceSignatures) -> Vec<RemovedId> {
    let mut out = Vec::new();
    for (name, before, after) in [
        ("papers", &base.papers, &next.papers),
        ("notes", &base.notes, &next.notes),
        ("folders", &base.folders, &next.folders),
        ("savedSearches", &base.saved_searches, &next.saved_searches),
        ("tagColorRecords", &base.tag_color_records, &next.tag_color_records),
    ] {
        out.extend(before.keys().filter(|id| !after.contains_key(*id)).map(|id| (name, id.clone())));
    }
    out
}

/// 将已提交的删除同步到签名缓存。
pub fn forget(sigs: &mut WorkspaceSignatures, removed: &[RemovedId]) {
    for (name, id) in removed {
        match *name {
            "papers" => &mut sigs.papers,
            "notes" => &mut sigs.notes,
            "folders" => &mut sigs.folders,
            "savedSearches" => &mut sigs.saved_searches,
            "tagColorRecords" => &mut sigs.tag_color_records,
            _ => continue,
        }.remove(id);
    }
}

/// 取得待删除行的当前签名与本地签名表。
fn current<'a>(
    conn: &Connection,
    base: &'a WorkspaceSignatures,
    cached: Option<&WorkspaceSignatures>,
    name: &str,
    id: &str,
) -> Result<(&'a BTreeMap<String, String>, Option<String>), DbError> {
    Ok(match name {
        "papers" => (&base.papers, lookup_sig(cached.map(|c| &c.papers), id, || {
            Ok(read_paper_by_id(conn, id)?.map(|mut p| { normalize_paper(&mut p); entity_signature(&p) }))
        })?),
        "notes" => (&base.notes, lookup_sig(cached.map(|c| &c.notes), id, || {
            Ok(read_note_by_id(conn, id)?.as_ref().map(entity_signature))
        })?),
        "folders" => (&base.folders, lookup_sig(cached.map(|c| &c.folders), id, || {
            Ok(read_folder_by_id(conn, id)?.as_ref().map(entity_signature))
        })?),
        "savedSearches" => (&base.saved_searches, lookup_sig(cached.map(|c| &c.saved_searches), id, || {
            Ok(read_saved_search_by_id(conn, id)?.as_ref().map(entity_signature))
        })?),
        "tagColorRecords" => (&base.tag_color_records, lookup_sig(cached.map(|c| &c.tag_color_records), id, || {
            Ok(read_tag_color_by_tag(conn, id)?.as_ref().map(entity_signature))
        })?),
        _ => return Err(DbError::Io("未知删除集合".into())),
    })
}

/// 优先读取全库归一化缓存，缺失时按单行回表。
fn lookup_sig(
    map: Option<&BTreeMap<String, String>>,
    id: &str,
    fallback: impl FnOnce() -> Result<Option<String>, DbError>,
) -> Result<Option<String>, DbError> {
    match map {
        Some(cached) => Ok(cached.get(id).cloned()),
        None => fallback(),
    }
}

/// 拒绝级联删除其他连接创建或修改的笔记。
fn has_other_notes(conn: &Connection, id: &str, removed: &[RemovedId]) -> Result<bool, DbError> {
    let mut stmt = conn.prepare("SELECT id FROM notes WHERE paper_id=?1").map_err(|e| DbError::Io(e.to_string()))?;
    let rows = stmt.query_map([id], |r| r.get::<_, String>(0)).map_err(|e| DbError::Io(e.to_string()))?;
    for row in rows {
        let key = row.map_err(|e| DbError::Io(e.to_string()))?;
        if !removed.contains(&("notes", key)) { return Ok(true); }
    }
    Ok(false)
}

/// 同一批撤销涉及投影和子表，冲突时整批回滚。
pub(crate) fn apply(
    conn: &Connection,
    removed: &[RemovedId],
    base: Option<&WorkspaceSignatures>,
    cached: Option<&WorkspaceSignatures>,
    rcpt: &mut SaveReceipt,
) -> Result<(), DbError> {
    let Some(base) = base else { return Ok(()) };
    let mut conflicts = Vec::new();
    for &(collection, ref id) in removed {
        let (map, actual) = current(conn, base, cached, collection, id)?;
        let Some(expected) = map.get(id) else { continue };
        if actual.as_ref().is_some_and(|s| s != expected)
            || (collection == "papers" && has_other_notes(conn, id, removed)?)
        {
            conflicts.push(SaveConflict { collection, id: id.clone() });
        } else {
            rcpt.removed.push((collection, id.clone()));
        }
    }
    if !conflicts.is_empty() { return Err(DbError::Conflict(conflicts)); }
    for (name, id) in &rcpt.removed { delete(conn, name, id)?; }
    Ok(())
}

/// 按集合删除行并清理相关索引。
fn delete(conn: &Connection, name: &str, id: &str) -> Result<(), DbError> {
    let sql = match name {
        "papers" => return delete_paper_cascade(conn, id).map_err(DbError::Io),
        "notes" => "DELETE FROM notes WHERE id=?1",
        "folders" => {
            conn.execute("DELETE FROM folder_items WHERE folder_id=?1", [id]).map_err(|e| DbError::Io(e.to_string()))?;
            "DELETE FROM folders WHERE id=?1"
        }
        "savedSearches" => "DELETE FROM saved_searches WHERE id=?1",
        "tagColorRecords" => "DELETE FROM tag_colors WHERE tag=?1",
        _ => return Err(DbError::Io("未知删除集合".into())),
    };
    conn.execute(sql, [id]).map_err(|e| DbError::Io(e.to_string()))?;
    Ok(())
}
