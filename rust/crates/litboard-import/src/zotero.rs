//! Zotero 本地 `zotero.sqlite` 只读导入（按 `sourceLibraryId + zoteroKey` 幂等补缺、不覆盖本地编辑）。

use litboard_model::{CreatorSnapshot, PaperSnapshot, WorkspaceSnapshot, normalize_paper};
use litboard_types::PaperId;
use rusqlite::{Connection, OpenFlags};
use std::collections::HashMap;
use std::path::Path;

/// Zotero 单次导入统计。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ZoteroImportStats {
    /// 新增文献数。
    pub added: usize,
    /// 按 `sourceLibraryId + zoteroKey` 幂等补缺的已有文献数。
    pub enriched: usize,
}

/// 以只读方式读取 Zotero SQLite 并幂等并入目标工作区（绝不覆盖本地非空编辑）。
pub fn import_zotero_sqlite(
    zotero_db_path: &Path,
    source_library_id: &str,
    workspace: &mut WorkspaceSnapshot,
    now: i64,
) -> Result<ZoteroImportStats, String> {
    let conn = Connection::open_with_flags(zotero_db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("open zotero sqlite: {e}"))?;
    let imported = read_zotero_items(&conn, source_library_id, now)?;
    let mut by_zkey: HashMap<(String, String), usize> = workspace
        .papers
        .iter()
        .enumerate()
        .filter(|(_, p)| p.deleted_at.is_none() && !p.zotero_key.is_empty())
        .map(|(i, p)| ((p.source_library_id.clone(), p.zotero_key.clone()), i))
        .collect();
    let mut stats = ZoteroImportStats::default();
    for item in imported {
        let lookup = (item.source_library_id.clone(), item.zotero_key.clone());
        if let Some(&idx) = by_zkey.get(&lookup) {
            fill_missing_fields(&mut workspace.papers[idx], &item);
            stats.enriched += 1;
        } else {
            by_zkey.insert(lookup, workspace.papers.len());
            workspace.papers.push(item);
            stats.added += 1;
        }
    }
    Ok(stats)
}

/// 读取 Zotero `items` + `itemData` + `creators` 表构造规范化文献。
fn read_zotero_items(conn: &Connection, source_lib: &str, now: i64) -> Result<Vec<PaperSnapshot>, String> {
    let mut stmt = conn.prepare(
        "SELECT i.itemID, i.key, t.typeName FROM items i
         JOIN itemTypes t ON t.itemTypeID = i.itemTypeID
         WHERE t.typeName NOT IN ('attachment', 'note', 'annotation')
           AND i.itemID NOT IN (SELECT itemID FROM deletedItems)",
    ).map_err(|e| e.to_string())?;
    let rows: Vec<(i64, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(rows.len());
    for (item_id, zkey, type_name) in rows {
        let fields = read_item_fields(conn, item_id)?;
        let creators = read_item_creators(conn, item_id)?;
        out.push(build_zotero_paper(&zkey, &type_name, source_lib, &fields, creators, now));
    }
    Ok(out)
}

/// 读取单条 Zotero 文献的字段键值表。
fn read_item_fields(conn: &Connection, item_id: i64) -> Result<HashMap<String, String>, String> {
    let mut stmt = conn.prepare(
        "SELECT f.fieldName, v.value FROM itemData d
         JOIN fields f ON f.fieldID = d.fieldID
         JOIN itemDataValues v ON v.valueID = d.valueID
         WHERE d.itemID = ?1",
    ).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([item_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    let mut map = HashMap::new();
    for row in rows {
        let (k, v) = row.map_err(|e| e.to_string())?;
        map.insert(k, v);
    }
    Ok(map)
}

/// 读取单条 Zotero 文献的有序创作者列表。
fn read_item_creators(conn: &Connection, item_id: i64) -> Result<Vec<CreatorSnapshot>, String> {
    let mut stmt = conn.prepare(
        "SELECT c.firstName, c.lastName, c.fieldMode FROM itemCreators ic
         JOIN creators c ON c.creatorID = ic.creatorID
         WHERE ic.itemID = ?1 ORDER BY ic.orderIndex",
    ).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([item_id], |r| Ok((
            r.get::<_, Option<String>>(0)?.unwrap_or_default(),
            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, Option<i64>>(2)?.unwrap_or(0),
        )))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let (first, last, mode) = row.map_err(|e| e.to_string())?;
        if mode == 1 {
            out.push(CreatorSnapshot { creator_type: "author".into(), family: "".into(), given: "".into(), name: last });
        } else {
            out.push(CreatorSnapshot { creator_type: "author".into(), family: last, given: first, name: "".into() });
        }
    }
    Ok(out)
}

/// 组装 Zotero 文献并执行规范化。
fn build_zotero_paper(
    zkey: &str,
    type_name: &str,
    source_lib: &str,
    fields: &HashMap<String, String>,
    creators: Vec<CreatorSnapshot>,
    now: i64,
) -> PaperSnapshot {
    let id = PaperId::new(format!("pz_{zkey}")).expect("zotero paper id");
    let mut p: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": id.as_str()})).expect("base");
    p.entry_type = match type_name {
        "conferencePaper" => "inproceedings",
        "book" => "book",
        "bookSection" => "incollection",
        "thesis" => "phdthesis",
        "report" => "report",
        "webpage" => "webpage",
        _ => "article",
    }.to_owned();
    p.original_type = type_name.to_owned();
    p.source_library_id = source_lib.to_owned();
    p.zotero_key = zkey.to_owned();
    p.title = fields.get("title").cloned().unwrap_or_default();
    p.venue = fields.get("publicationTitle").or_else(|| fields.get("proceedingsTitle")).cloned().unwrap_or_default();
    p.doi = fields.get("DOI").cloned().unwrap_or_default();
    p.url = fields.get("url").cloned().unwrap_or_default();
    p.abstract_text = fields.get("abstractNote").cloned().unwrap_or_default();
    p.date = fields.get("date").cloned().unwrap_or_default();
    p.creators = creators;
    p.added_at = now;
    p.updated_at = now;
    normalize_paper(&mut p);
    p
}

/// 仅补全本地缺失字段，绝不覆盖用户已编辑的非空字段。
fn fill_missing_fields(local: &mut PaperSnapshot, zot: &PaperSnapshot) {
    if local.doi.is_empty() && !zot.doi.is_empty() { local.doi = zot.doi.clone(); }
    if local.venue.is_empty() && !zot.venue.is_empty() { local.venue = zot.venue.clone(); }
    if local.abstract_text.is_empty() && !zot.abstract_text.is_empty() { local.abstract_text = zot.abstract_text.clone(); }
    if local.url.is_empty() && !zot.url.is_empty() { local.url = zot.url.clone(); }
    if local.creators.is_empty() && !zot.creators.is_empty() {
        local.creators = zot.creators.clone();
        local.authors = zot.authors.clone();
    }
}
