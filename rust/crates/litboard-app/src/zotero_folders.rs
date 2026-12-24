//! 只读转换 Zotero 集合层级与文献归属。

use litboard_model::{FolderSnapshot, WorkspaceSnapshot};
use rusqlite::{Connection, OpenFlags};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

struct Collection {
    id: i64,
    name: String,
    parent: Option<i64>,
    key: String,
}

/// 兼容早期 Zotero 库及缺少集合表的最小库。
fn read_collections(db: &Connection, source: &str) -> Result<Vec<Collection>, String> {
    let columns = db.prepare("PRAGMA table_info(collections)").and_then(|mut query| {
        query.query_map([], |row| row.get::<_, String>(1))?.collect::<Result<BTreeSet<_>, _>>()
    }).map_err(|e| e.to_string())?;
    if columns.is_empty() { return Ok(Vec::new()); }
    let parent = if columns.contains("parentCollectionID") { "parentCollectionID" } else { "NULL" };
    let key = if columns.contains("key") { "key" } else { "CAST(collectionID AS TEXT)" };
    let filter = if columns.contains("libraryID") { format!("WHERE libraryID={}", source.strip_prefix("zotero:").and_then(|id| id.parse::<i64>().ok()).unwrap_or(1)) } else { String::new() };
    let sql = format!("SELECT collectionID, collectionName, {parent}, {key} FROM collections {filter} ORDER BY collectionID");
    let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
    stmt.query_map([], |row| Ok(Collection {
        id: row.get(0)?, name: row.get(1)?, parent: row.get(2)?, key: row.get(3)?,
    })).and_then(Iterator::collect).map_err(|e| e.to_string())
}

/// 预览和确认复用同一只读集合解析。
pub(super) fn count_collections(sqlite: &Path, source: &str) -> Result<usize, String> {
    let db = Connection::open_with_flags(sqlite, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
    read_collections(&db, source).map(|items| items.len())
}

/// 按来源库与集合键生成稳定 ID，重复导入不会创建额外目录。
fn collection_ids(ws: &WorkspaceSnapshot, collections: &[Collection], source: &str) -> BTreeMap<i64, String> {
    collections.iter().map(|col| {
        let stable = format!("fzc_{}", crate::settings_ops_extra::sha256_hex(format!("{source}:{}", col.key).as_bytes()));
        let legacy = ws.folders.iter().filter(|f| f.deleted_at.is_none() && f.id.starts_with("f_zot_")
            && f.name == col.name && f.parent_id.is_empty() && col.parent.is_none()).collect::<Vec<_>>();
        let id = if ws.folders.iter().any(|f| f.id == stable) || legacy.len() != 1
            || collections.iter().filter(|c| c.name == col.name).count() != 1 { stable } else { legacy[0].id.clone() };
        (col.id, id)
    }).collect()
}

/// 导入集合层级并关联来源一致的文献，保留用户自行建立的文件夹。
pub(super) fn import_zotero_collections(sqlite: &Path, source: &str, ws: &mut WorkspaceSnapshot, now: i64) -> Result<usize, String> {
    let db = Connection::open_with_flags(sqlite, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
    let collections = read_collections(&db, source)?;
    let ids = collection_ids(ws, &collections, source);
    let added = append_folders(ws, collections, &ids, now);
    attach_membership(&db, source, ws, &ids, now)?;
    Ok(added)
}

/// 按集合层级添加尚不存在的文件夹并计数。
fn append_folders(ws: &mut WorkspaceSnapshot, collections: Vec<Collection>, ids: &BTreeMap<i64, String>, now: i64) -> usize {
    let mut added = 0;
    for col in collections {
        let id = &ids[&col.id];
        if ws.folders.iter().any(|f| f.id == *id) { continue; }
        let parent_id = col.parent.and_then(|parent| ids.get(&parent)).cloned().unwrap_or_default();
        ws.folders.push(FolderSnapshot { id: id.clone(), name: col.name, parent_id,
            updated_at: now, sort_index: ws.folders.len() as i64, deleted_at: None });
        added += 1;
    }
    added
}

/// 按来源库及文献键补充Zotero集合归属。
fn attach_membership(db: &Connection, source: &str, ws: &mut WorkspaceSnapshot,
    ids: &BTreeMap<i64, String>, now: i64) -> Result<(), String> {
    let exists = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='collectionItems')", [], |r| r.get::<_, bool>(0)).map_err(|e| e.to_string())?;
    if !exists { return Ok(()); }
    let lib_id = source.strip_prefix("zotero:").and_then(|id| id.parse::<i64>().ok()).unwrap_or(1);
    let sql = format!("SELECT c.collectionID, i.key FROM collectionItems c JOIN items i ON c.itemID=i.itemID WHERE i.libraryID={lib_id}");
    let mut stmt = db.prepare(&sql).or_else(|_| db.prepare("SELECT c.collectionID, i.key FROM collectionItems c JOIN items i ON c.itemID=i.itemID")).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
    let mut memberships: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for row in rows {
        let (collection, key) = row.map_err(|e| e.to_string())?;
        if let Some(id) = ids.get(&collection) { memberships.entry(key).or_default().insert(id.clone()); }
    }
    for paper in ws.papers.iter_mut().filter(|p| p.source_library_id == source && p.deleted_at.is_none()) {
        let Some(folders) = memberships.get(&paper.zotero_key) else { continue };
        for folder in folders {
            if !paper.folder_ids.contains(folder) { paper.folder_ids.push(folder.clone()); paper.updated_at = now; }
        }
    }
    Ok(())
}
