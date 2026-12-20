//! Zotero 本地 SQLite 提取：读取文献、创作者、附件、批注与子笔记。

use crate::IntegrationError;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub use crate::zotero_cloud::{
    ExtractedPdf, ZoteroCloudMigrationReport, extract_first_pdf_from_zip,
    migrate_zotero_cloud_attachments,
};

/// Zotero 单条原始文献记录。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroRawItem {
    /// Zotero 条目键（如 `ABCD1234`）。
    pub zotero_key: String,
    /// 条目类型（如 `journalArticle`）。
    pub item_type: String,
    /// 标题。
    pub title: String,
    /// 作者列表。
    pub authors: Vec<String>,
    /// 年份。
    pub year: Option<i64>,
    /// 期刊或会议名。
    pub venue: String,
    /// DOI。
    pub doi: String,
    /// 摘要。
    pub abstract_text: String,
    /// 标签列表。
    pub tags: Vec<String>,
    /// 关联的附件列表。
    pub attachments: Vec<ZoteroRawAttachment>,
    /// 关联的批注列表。
    pub annotations: Vec<ZoteroRawAnnotation>,
    /// 关联的笔记列表。
    pub notes: Vec<ZoteroRawNote>,
}

/// Zotero 原始附件记录。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroRawAttachment {
    /// Zotero 附件键。
    pub zotero_key: String,
    /// 附件类型（`pdf` / `epub` / `file`）。
    pub kind: String,
    /// 文件名。
    pub file_name: String,
    /// 本地源文件路径（可选）。
    pub source_path: String,
}

/// Zotero 原始批注记录。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroRawAnnotation {
    /// Zotero 批注键。
    pub zotero_key: String,
    /// 所属附件 Zotero 键。
    pub parent_attachment_key: String,
    /// 批注类型（`highlight` / `note` / `underline`）。
    pub kind: String,
    /// 颜色值。
    pub color: String,
    /// 摘录正文。
    pub text: String,
    /// 批注评论。
    pub comment: String,
    /// 0 基页码。
    pub page_index: Option<i64>,
}

/// Zotero 原始笔记记录。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroRawNote {
    /// Zotero 笔记键。
    pub zotero_key: String,
    /// 笔记标题。
    pub title: String,
    /// 笔记内容。
    pub content: String,
}

/// 一次 Zotero 导入批次载荷。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroImportBatch {
    /// 来源 Zotero 库标识（如 `zotero:1`）。
    pub source_library_id: String,
    /// 待导入的文献列表。
    pub items: Vec<ZoteroRawItem>,
}

/// 以只读方式读取 Zotero SQLite（`zotero.sqlite`）中的文献、附件与批注。
pub fn read_zotero_sqlite(db_path: &Path) -> Result<ZoteroImportBatch, IntegrationError> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let lib_id: i64 = conn
        .query_row("SELECT libraryID FROM libraries LIMIT 1", [], |r| r.get(0))
        .unwrap_or(1);
    let mut items = load_top_items(&conn)?;
    for item in &mut items {
        item.attachments = load_item_attachments(&conn, &item.zotero_key)?;
        item.annotations = load_item_annotations(&conn, &item.zotero_key)?;
        item.notes = load_item_notes(&conn, &item.zotero_key)?;
    }
    Ok(ZoteroImportBatch { source_library_id: format!("zotero:{lib_id}"), items })
}

/// 读取顶层 Zotero 文献元数据（若存在 `deletedItems` 表则排除回收站条目）。
fn load_top_items(conn: &Connection) -> Result<Vec<ZoteroRawItem>, IntegrationError> {
    let has_deleted: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='deletedItems'",
            [],
            |_| Ok(()),
        )
        .is_ok();
    let sql = if has_deleted {
        "SELECT i.itemID, i.key, t.typeName FROM items i \
         JOIN itemTypes t ON t.itemTypeID = i.itemTypeID \
         WHERE t.typeName NOT IN ('attachment','note','annotation') \
           AND i.itemID NOT IN (SELECT itemID FROM deletedItems) \
         ORDER BY i.itemID"
    } else {
        "SELECT i.itemID, i.key, t.typeName FROM items i \
         JOIN itemTypes t ON t.itemTypeID = i.itemTypeID \
         WHERE t.typeName NOT IN ('attachment','note','annotation') \
         ORDER BY i.itemID"
    };
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let mut out = Vec::new();
    for row in rows {
        let (item_id, key, item_type) = row.map_err(|e| IntegrationError::Database(e.to_string()))?;
        let fields = load_item_fields(conn, item_id)?;
        out.push(ZoteroRawItem {
            zotero_key: key,
            item_type,
            title: fields.get("title").cloned().unwrap_or_default(),
            authors: load_item_authors(conn, item_id)?,
            year: fields.get("date").and_then(|d| d.get(..4)).and_then(|y| y.parse().ok()),
            venue: fields.get("publicationTitle").cloned().unwrap_or_default(),
            doi: fields.get("DOI").cloned().unwrap_or_default(),
            abstract_text: fields.get("abstractNote").cloned().unwrap_or_default(),
            ..Default::default()
        });
    }
    Ok(out)
}

/// 读取单条目的字段键值对。
fn load_item_fields(conn: &Connection, item_id: i64) -> Result<BTreeMap<String, String>, IntegrationError> {
    let mut stmt = conn
        .prepare(
            "SELECT f.fieldName, v.value FROM itemData d \
             JOIN fields f ON f.fieldID = d.fieldID \
             JOIN itemDataValues v ON v.valueID = d.valueID WHERE d.itemID = ?1",
        )
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = stmt
        .query_map([item_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let mut map = BTreeMap::new();
    for r in rows {
        let (k, v) = r.map_err(|e| IntegrationError::Database(e.to_string()))?;
        map.insert(k, v);
    }
    Ok(map)
}

/// 读取单条目的作者名列表。
fn load_item_authors(conn: &Connection, item_id: i64) -> Result<Vec<String>, IntegrationError> {
    let mut stmt = conn
        .prepare(
            "SELECT c.firstName, c.lastName FROM itemCreators ic \
             JOIN creators c ON c.creatorID = ic.creatorID \
             WHERE ic.itemID = ?1 ORDER BY ic.orderIndex",
        )
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = stmt
        .query_map([item_id], |r| {
            let first = r.get::<_, Option<String>>(0)?.unwrap_or_default();
            let last = r.get::<_, Option<String>>(1)?.unwrap_or_default();
            Ok(if first.is_empty() { last } else { format!("{last}, {first}") })
        })
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| IntegrationError::Database(e.to_string()))
}

/// 读取挂在指定文献键下的附件列表。
fn load_item_attachments(conn: &Connection, parent_key: &str) -> Result<Vec<ZoteroRawAttachment>, IntegrationError> {
    let mut stmt = conn
        .prepare(
            "SELECT a.key, ia.contentType, ia.path FROM itemAttachments ia \
             JOIN items a ON a.itemID = ia.itemID \
             JOIN items p ON p.itemID = ia.parentItemID WHERE p.key = ?1",
        )
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = stmt
        .query_map([parent_key], |r| {
            let key: String = r.get(0)?;
            let mime = r.get::<_, Option<String>>(1)?.unwrap_or_default();
            let raw_path = r.get::<_, Option<String>>(2)?.unwrap_or_default();
            let file_name = raw_path.strip_prefix("storage:").unwrap_or(&raw_path).to_owned();
            let kind = if mime.contains("pdf") || file_name.to_ascii_lowercase().ends_with(".pdf") { "pdf" } else { "file" };
            Ok(ZoteroRawAttachment { zotero_key: key, kind: kind.into(), file_name, source_path: raw_path })
        })
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| IntegrationError::Database(e.to_string()))
}

/// 读取挂在指定文献附件下的批注列表。
fn load_item_annotations(conn: &Connection, parent_key: &str) -> Result<Vec<ZoteroRawAnnotation>, IntegrationError> {
    let mut stmt = conn
        .prepare(
            "SELECT an.key, att.key, ia.type, ia.color, ia.text, ia.comment, ia.pageLabel \
             FROM itemAnnotations ia \
             JOIN items an ON an.itemID = ia.itemID \
             JOIN items att ON att.itemID = ia.parentItemID \
             JOIN itemAttachments a ON a.itemID = att.itemID \
             JOIN items p ON p.itemID = a.parentItemID WHERE p.key = ?1",
        )
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = stmt
        .query_map([parent_key], |r| {
            let page_idx = r.get::<_, Option<String>>(6)?.and_then(|s| s.parse::<i64>().ok()).map(|n| (n - 1).max(0));
            Ok(ZoteroRawAnnotation {
                zotero_key: r.get(0)?,
                parent_attachment_key: r.get(1)?,
                kind: r.get::<_, Option<String>>(2)?.unwrap_or_else(|| "highlight".into()),
                color: r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "#ffd400".into()),
                text: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                comment: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                page_index: page_idx,
            })
        })
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| IntegrationError::Database(e.to_string()))
}

/// 读取挂在指定文献下的子笔记列表。
fn load_item_notes(conn: &Connection, parent_key: &str) -> Result<Vec<ZoteroRawNote>, IntegrationError> {
    let mut stmt = conn
        .prepare(
            "SELECT n.key, ino.title, ino.note FROM itemNotes ino \
             JOIN items n ON n.itemID = ino.itemID \
             JOIN items p ON p.itemID = ino.parentItemID WHERE p.key = ?1",
        )
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = stmt
        .query_map([parent_key], |r| {
            Ok(ZoteroRawNote {
                zotero_key: r.get(0)?,
                title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                content: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            })
        })
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| IntegrationError::Database(e.to_string()))
}
