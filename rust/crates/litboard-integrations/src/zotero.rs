//! Zotero 本地 SQLite 提取：读取文献、创作者、附件、批注与子笔记。

use crate::IntegrationError;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
#[path = "zotero_diagnostics.rs"]
mod diagnostics;
pub use diagnostics::{ZoteroIssue, ZoteroReadOutcome};
use diagnostics::{diagnose_fields, diagnose_unloaded, load_item_creators, load_tags, read_child, read_child_rows, resolve_attachments, table_exists};
#[path = "zotero_positions.rs"]
mod positions;
#[path = "zotero_library.rs"]
mod library;
#[path = "zotero_children.rs"]
mod children;
use children::{load_item_attachments, load_item_annotations, load_item_notes};

pub use crate::zotero_cloud::{
    ExtractedPdf, ZoteroCloudMigrationReport, extract_first_pdf_from_zip,
    migrate_zotero_cloud_attachments,
};

pub(crate) const MAPPED_FIELDS: &[&str] = &["title", "date", "publicationTitle", "proceedingsTitle", "bookTitle", "conferenceName", "university",
    "DOI", "abstractNote", "url", "volume", "issue", "pages", "publisher", "place", "edition", "language", "ISSN", "ISBN",
    "journalAbbreviation", "accessDate", "series", "seriesTitle"];

/// Zotero 单条原始文献记录。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoteroRawItem {
    /// Zotero 条目键（如 `ABCD1234`）。
    pub zotero_key: String,
    /// 源数据库条目标识。
    #[serde(default)]
    pub item_id: i64,
    /// 关联文献的 Zotero 键。
    #[serde(default)]
    pub related_keys: Vec<String>,
    /// 已转换为链接的附件键。
    #[serde(default)]
    pub linked_attachment_keys: Vec<String>,
    /// 条目类型（如 `journalArticle`）。
    pub item_type: String,
    /// 标题。
    pub title: String,
    /// 作者列表。
    pub authors: Vec<String>,
    /// 结构化创作者及机构作者信息。
    #[serde(default)]
    pub creators: Vec<litboard_protocol::CreatorSnapshot>,
    /// 源库字段，用于保留可映射的扩展元数据。
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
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
    /// 原始批注位置。
    #[serde(default)]
    pub position: String,
    /// 解析后的矩形。
    #[serde(default)]
    pub rects: Vec<[f64; 4]>,
    /// 手写点列。
    #[serde(default)]
    pub points: Option<Vec<[f64; 2]>>,
    /// 截图源路径。
    #[serde(default)]
    pub image_path: String,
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
    /// 是否为旧版 Extra 中的 Markdown。
    #[serde(default)]
    pub markdown: bool,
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
    let outcome = read_batch(db_path, false)?;
    if outcome.issues.iter().any(|issue| issue.category == "failed") {
        return Err(IntegrationError::Database("Zotero 部分记录读取失败".into()));
    }
    Ok(outcome.batch)
}

/// 用于导入向导的扫描，解析本地附件并保留转换诊断。
pub fn read_zotero_sqlite_with_report(db_path: &Path) -> Result<ZoteroReadOutcome, IntegrationError> {
    read_batch(db_path, true)
}

/// 只读扫描Zotero文献及子记录，汇总导入诊断。
fn read_batch(db_path: &Path, verify_paths: bool) -> Result<ZoteroReadOutcome, IntegrationError> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let lib_id = library::personal_library(&conn);
    let mut issues = Vec::new();
    let mut items = load_top_items(&conn, lib_id, &mut issues)?;
    let deleted = diagnostics::deleted_keys(&conn)?;
    for item in &mut items {
        load_children(&conn, item, &mut issues);
        item.attachments.retain(|a| !deleted.contains(&a.zotero_key));
        item.annotations.retain(|a| !deleted.contains(&a.zotero_key));
        item.notes.retain(|n| !deleted.contains(&n.zotero_key));
        children::finish_attachments(item, &mut issues);
        library::legacy_markdown(item, &mut issues);
        diagnostics::parse_annotations(item, &mut issues);
        if verify_paths { resolve_attachments(db_path.parent().unwrap_or(Path::new("")), item, &mut issues); }
    }
    let topic_notes = children::load_topic_notes(&conn, lib_id, &deleted, &mut issues);
    if verify_paths { for note in &topic_notes { diagnostics::diagnose_note(note, "", &mut issues); } }
    issues.retain(|i| !deleted.contains(&i.key));
    library::load_relations(&conn, &mut items, &mut issues);
    diagnose_unloaded(&conn, &items, &topic_notes, &mut issues)?;
    let tag_colors = library::load_tag_colors(&conn, lib_id, &mut issues);
    Ok(ZoteroReadOutcome { batch: ZoteroImportBatch { source_library_id: format!("zotero:{lib_id}"), items }, issues, tag_colors, topic_notes })
}

/// 读取文献所属附件、批注和笔记并记录读取错误。
fn load_children(conn: &Connection, item: &mut ZoteroRawItem, issues: &mut Vec<ZoteroIssue>) {
    let id = item.item_id;
    let key = &item.zotero_key;
    if table_exists(conn, "itemAttachments") { item.attachments = read_child(load_item_attachments(conn, id, key, issues), "attachment", key, issues); }
    if table_exists(conn, "itemAnnotations") { item.annotations = read_child(load_item_annotations(conn, id, key, issues), "annotation", key, issues); }
    if table_exists(conn, "itemNotes") { item.notes = read_child(load_item_notes(conn, id, key, issues), "note", key, issues); }
}


/// 读取顶层 Zotero 文献元数据（若存在 `deletedItems` 表则排除回收站条目）。
fn load_top_items(conn: &Connection, lib_id: i64, issues: &mut Vec<ZoteroIssue>) -> Result<Vec<ZoteroRawItem>, IntegrationError> {
    let library = library::personal_filter(conn, "i", lib_id);
    let deleted = if table_exists(conn, "deletedItems") { "AND i.itemID NOT IN (SELECT itemID FROM deletedItems)" } else { "" };
    let standalone = if table_exists(conn, "itemAttachments") { "OR (t.typeName='attachment' AND EXISTS(SELECT 1 FROM itemAttachments a WHERE a.itemID=i.itemID AND a.parentItemID IS NULL))" } else { "" };
    let sql = format!("SELECT i.itemID, i.key, t.typeName FROM items i JOIN itemTypes t ON t.itemTypeID=i.itemTypeID \
        WHERE (t.typeName NOT IN ('attachment','note','annotation') {standalone}) {library} {deleted} ORDER BY i.itemID");
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let mut out = Vec::new();
    for (index, row) in rows.enumerate() {
        let Ok((item_id, key, item_type)) = row else {
            issues.push(ZoteroIssue::new("failed", "paper", &format!("row-{}", index + 1), "", "无法读取条目键或类型"));
            continue;
        };
        if let Some(item) = read_raw_item(conn, item_id, key, item_type, issues) { out.push(item); }
    }
    Ok(out)
}

/// 读取题录字段、创作者和标签，构造原始导入记录。
fn read_raw_item(conn: &Connection, item_id: i64, key: String, item_type: String, issues: &mut Vec<ZoteroIssue>) -> Option<ZoteroRawItem> {
    let Ok(fields) = load_item_fields(conn, item_id, &key, issues) else {
        issues.push(ZoteroIssue::new("failed", "paper", &key, "", "读取文献字段失败"));
        return None;
    };
    diagnose_fields(&key, &item_type, &fields, issues);
    let creators = read_child(load_item_creators(conn, item_id), "creator", &key, issues);
    let tags = read_child(load_tags(conn, item_id), "tag", &key, issues);
    let mut item = build_raw_item(key, item_type, fields, creators, tags);
    item.item_id = item_id;
    Some(item)
}

/// 将 Zotero 题录字段组装成导入记录。
fn build_raw_item(key: String, item_type: String, fields: BTreeMap<String, String>, creators: Vec<litboard_protocol::CreatorSnapshot>, tags: Vec<String>) -> ZoteroRawItem {
    let authors = creators.iter().map(|c| if !c.name.is_empty() { c.name.clone() } else if c.given.is_empty() { c.family.clone() } else { format!("{}, {}", c.family, c.given) }).collect();
    ZoteroRawItem {
        zotero_key: key, item_type, authors, creators, tags,
        title: fields.get("title").cloned().unwrap_or_default(),
        year: fields.get("date").and_then(|d| d.get(..4)).and_then(|y| y.parse().ok()),
        venue: ["publicationTitle", "proceedingsTitle", "bookTitle", "conferenceName", "university"].iter()
            .find_map(|name| fields.get(*name).filter(|v| !v.is_empty())).cloned().unwrap_or_default(),
        doi: fields.get("DOI").cloned().unwrap_or_default(),
        abstract_text: fields.get("abstractNote").cloned().unwrap_or_default(),
        fields,
        ..Default::default()
    }
}

/// 读取单条目的字段键值对。
fn load_item_fields(conn: &Connection, item_id: i64, key: &str, issues: &mut Vec<ZoteroIssue>) -> Result<BTreeMap<String, String>, IntegrationError> {
    let mut stmt = conn.prepare("SELECT f.fieldName, v.value FROM itemData d JOIN fields f ON f.fieldID=d.fieldID JOIN itemDataValues v ON v.valueID=d.valueID WHERE d.itemID=?1")
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let mut rows = stmt.query([item_id]).map_err(|e| IntegrationError::Database(e.to_string()))?;
    let mut map = BTreeMap::new();
    let mut failed = false;
    while let Some(row) = rows.next().map_err(|e| IntegrationError::Database(e.to_string()))? {
        let name = row.get::<_, String>(0).unwrap_or_else(|_| "unknown field".into());
        match row.get::<_, String>(1) {
            Ok(value) => { map.insert(name, value); }
            Err(_) => {
                failed = true;
                issues.push(ZoteroIssue::new("unconverted", "paper", key, "", format!("{name}：源字段值无法读取")));
            }
        }
    }
    if failed && map.is_empty() { return Err(IntegrationError::Database("所有文献字段读取失败".into())); }
    Ok(map)
}
