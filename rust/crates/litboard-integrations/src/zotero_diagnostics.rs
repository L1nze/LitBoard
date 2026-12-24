//! Zotero 只读扫描与转换的逐项诊断。

use super::*;
use std::collections::BTreeSet;
use std::path::{Component, PathBuf};

/// 可追踪的导入或迁移明细，不含认证信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoteroIssue {
    /// 分类：missing、failed、unconverted、skipped、conflict 或 restored。
    pub category: String,
    /// 条目类型。
    pub entity: String,
    /// Zotero 原始键。
    pub key: String,
    /// 所属文献键（如有）。
    pub parent_key: String,
    /// 可读原因或字段名。
    pub detail: String,
}

impl ZoteroIssue {
    /// 构造单项报告记录。
    pub fn new(category: &str, entity: &str, key: &str, parent: &str, detail: impl Into<String>) -> Self {
        Self { category: category.into(), entity: entity.into(), key: key.into(), parent_key: parent.into(), detail: detail.into() }
    }
}

/// 扫描出的原始批次及所见转换问题。
pub struct ZoteroReadOutcome {
    /// 待合并的文献批次。
    pub batch: ZoteroImportBatch,
    /// 源库与转换明细。
    pub issues: Vec<ZoteroIssue>,
    /// 源库标签颜色。
    pub tag_colors: BTreeMap<String, String>,
    /// 个人库的独立笔记。
    pub topic_notes: Vec<ZoteroRawNote>,
}

/// 查询指定SQLite数据表是否存在。
pub(super) fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)", [name], |r| r.get(0)).unwrap_or(false)
}

/// 读取Zotero回收站条目键集合。
pub(super) fn deleted_keys(conn: &Connection) -> Result<BTreeSet<String>, IntegrationError> {
    if !table_exists(conn, "deletedItems") { return Ok(BTreeSet::new()); }
    let filter = library::personal_filter(conn, "i", library::personal_library(conn));
    let mut query = conn.prepare(&format!("SELECT i.key FROM items i JOIN deletedItems d ON d.itemID=i.itemID WHERE 1=1 {filter}")).map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = query.query_map([], |row| row.get::<_, String>(0)).map_err(|e| IntegrationError::Database(e.to_string()))?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// 报告文献未映射字段、无效年份及不支持的类型。
pub(super) fn diagnose_fields(key: &str, kind: &str, fields: &BTreeMap<String, String>, issues: &mut Vec<ZoteroIssue>) {
    for (field, value) in fields.iter().filter(|(_, v)| !v.trim().is_empty()) {
        let detail = if matches!(field.as_str(), "date" | "accessDate") && !value.get(..4).and_then(|v| v.parse::<i64>().ok()).is_some_and(|year| (1000..=3000).contains(&year)) {
            Some(format!("{field}：无法识别有效年份"))
        } else if !MAPPED_FIELDS.contains(&field.as_str()) { Some(format!("{field}：当前转换器保留源字段，未完全映射")) } else { None };
        if let Some(detail) = detail { issues.push(ZoteroIssue::new("unconverted", "paper", key, "", detail)); }
    }
    if !matches!(kind, "journalArticle" | "conferencePaper" | "book" | "bookSection" | "thesis" | "report" | "webpage" | "newspaperArticle" | "preprint" | "patent") {
        issues.push(ZoteroIssue::new("unconverted", "paper", key, "", format!("itemType：{kind} 将按 article 导入，保留 originalType")));
    }
}

/// 按名称排序读取指定Zotero条目的标签。
pub(super) fn load_tags(conn: &Connection, item_id: i64) -> Result<Vec<String>, IntegrationError> {
    if !table_exists(conn, "itemTags") && !table_exists(conn, "tags") { return Ok(Vec::new()); }
    let mut query = conn.prepare("SELECT t.name FROM itemTags it JOIN tags t ON t.tagID=it.tagID WHERE it.itemID=?1 ORDER BY t.name")
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    query.query_map([item_id], |r| r.get::<_, String>(0)).and_then(Iterator::collect).map_err(|e| IntegrationError::Database(e.to_string()))
}

/// 单项错误记录为报告，保留其他可读数据。
pub(super) fn read_child<T: Default>(result: Result<T, IntegrationError>, entity: &str, parent: &str, issues: &mut Vec<ZoteroIssue>) -> T {
    match result {
        Ok(value) => value,
        Err(_) => {
            issues.push(ZoteroIssue::new("failed", entity, parent, parent, "读取或转换所属记录失败"));
            T::default()
        }
    }
}

/// 单条子记录失败时仍保留可读取的兄弟记录。
pub(super) fn read_child_rows<T>(conn: &Connection, sql: &str, id: i64, entity: &str, parent: &str, issues: &mut Vec<ZoteroIssue>,
    mut decode: impl FnMut(&rusqlite::Row<'_>, String) -> rusqlite::Result<T>) -> Result<Vec<T>, IntegrationError> {
    let mut query = conn.prepare(sql).map_err(|e| IntegrationError::Database(e.to_string()))?;
    let mut rows = query.query([id]).map_err(|e| IntegrationError::Database(e.to_string()))?;
    let mut records = Vec::new();
    while let Some(row) = rows.next().map_err(|e| IntegrationError::Database(e.to_string()))? {
        let key = row.get::<_, String>(0).unwrap_or_default();
        if !key.trim().is_empty() && let Ok(record) = decode(row, key.clone()) {
            records.push(record);
        } else {
            issues.push(ZoteroIssue::new("failed", entity, &key, parent, "无法读取或转换子记录字段"));
        }
    }
    Ok(records)
}

/// Zotero storage 路径必须留在所属附件目录，外部绝对链接保持只读。
fn resolve_path(root: &Path, key: &str, raw: &str) -> Result<PathBuf, &'static str> {
    if let Some((prefix, relative)) = raw.split_once(':') && prefix.eq_ignore_ascii_case("storage") {
        let key_path = Path::new(key);
        let path = Path::new(relative);
        let valid = |p: &Path| !p.as_os_str().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)));
        if !valid(key_path) || key_path.components().count() != 1 || !valid(path) { return Err("storage 路径非法"); }
        let base = root.join("storage").join(key);
        let target = base.join(path);
        if !target.is_file() { return Err("源文件不存在或尚未下载"); }
        let (Ok(actual), Ok(root)) = (target.canonicalize(), root.canonicalize()) else { return Err("无法读取源文件路径") };
        if !actual.starts_with(root.join("storage").join(key)) { return Err("storage 路径超出附件目录"); }
        if std::fs::File::open(&actual).is_err() { return Err("源文件不可读"); }
        return Ok(actual);
    }
    if raw.is_empty() { return Err("源文件不存在或尚未下载"); }
    let candidate = Path::new(raw);
    if !candidate.is_absolute() { return Err("相对路径缺少基准目录"); }
    if !candidate.is_file() { return Err("源文件不存在或尚未下载"); }
    if std::fs::File::open(candidate).is_err() { return Err("源文件不可读"); }
    Ok(candidate.to_path_buf())
}

/// 报告缺失文件，保留附件键以便后续云端迁移。
pub(super) fn resolve_attachments(root: &Path, item: &mut ZoteroRawItem, issues: &mut Vec<ZoteroIssue>) {
    for asset in &mut item.attachments {
        asset.file_name = asset.file_name.replace('\\', "/").rsplit('/').next().unwrap_or_default().to_owned();
        match resolve_path(root, &asset.zotero_key, &asset.source_path) {
            Ok(path) => {
                let path = if asset.kind == "snapshot" && asset.source_path.starts_with("storage:") {
                    root.join("storage").join(&asset.zotero_key).canonicalize().unwrap_or(path)
                } else { path };
                asset.source_path = path.to_string_lossy().into_owned();
            }
            Err(reason) => {
                issues.push(ZoteroIssue::new("missing", "attachment", &asset.zotero_key, &item.zotero_key,
                    format!("{}：{reason}", asset.file_name)));
                asset.source_path.clear();
            }
        }
    }
    resolve_annotation_images(root, item, issues);
    for note in &item.notes { diagnose_note(note, &item.zotero_key, issues); }
}

/// 记录保留原文的富文本节点。
pub(super) fn diagnose_note(note: &ZoteroRawNote, parent: &str, issues: &mut Vec<ZoteroIssue>) {
    if !note.markdown && (note.content.contains("data-citation") || note.content.contains("<img") || note.content.contains("<table")) {
        issues.push(ZoteroIssue::new("unconverted", "note", &note.zotero_key, parent, "引文、图片或表格保留源 HTML，未转换为 LitBoard 内部节点"));
    }
}

/// 解析批注位置和类型并报告未转换值。
pub(super) fn parse_annotations(item: &mut ZoteroRawItem, issues: &mut Vec<ZoteroIssue>) {
    for ann in &mut item.annotations {
        if !positions::normalize_kind(ann) {
            issues.push(ZoteroIssue::new("unconverted", "annotation", &ann.zotero_key, &item.zotero_key, format!("批注类型 {} 未转换，保留为笔记批注", ann.kind)));
            ann.kind = "note".into();
        }
        if !positions::parse_position(ann) {
            issues.push(ZoteroIssue::new("unconverted", "annotation", &ann.zotero_key, &item.zotero_key, format!("position：无效原始批注位置 {}", ann.position)));
        }
        if ann.page_index.is_none() {
            issues.push(ZoteroIssue::new("unconverted", "annotation", &ann.zotero_key, &item.zotero_key, "页码无法识别"));
        }
    }
}

/// 查找截图文件并记录缺失资源。
fn resolve_annotation_images(root: &Path, item: &mut ZoteroRawItem, issues: &mut Vec<ZoteroIssue>) {
    for ann in &mut item.annotations {
        if ann.kind == "snapshot" {
            ann.image_path = positions::resolve_image(root, ann).unwrap_or_default();
            if ann.image_path.is_empty() { issues.push(ZoteroIssue::new("missing", "annotation-image", &ann.zotero_key, &item.zotero_key, "截图图片不存在")); }
        } else { ann.image_path.clear(); }
    }
}

/// 标明未进入转换批次的独立/孤立子条目。
pub(super) fn diagnose_unloaded(conn: &Connection, items: &[ZoteroRawItem], topic_notes: &[ZoteroRawNote], issues: &mut Vec<ZoteroIssue>) -> Result<(), IntegrationError> {
    let loaded: BTreeSet<&str> = items.iter().flat_map(|i| i.attachments.iter().map(|a| a.zotero_key.as_str())
        .chain(i.notes.iter().map(|n| n.zotero_key.as_str())).chain(i.annotations.iter().map(|a| a.zotero_key.as_str())).chain(i.linked_attachment_keys.iter().map(String::as_str)))
        .chain(topic_notes.iter().map(|n| n.zotero_key.as_str())).collect();
    let failed_keys: BTreeSet<String> = issues.iter().filter(|issue| issue.category == "failed").map(|issue| issue.key.clone()).collect();
    let filter = if table_exists(conn, "deletedItems") { "AND i.itemID NOT IN (SELECT itemID FROM deletedItems)" } else { "" };
    let library_filter = library::personal_filter(conn, "i", library::personal_library(conn));
    let sql = format!("SELECT i.key,t.typeName FROM items i JOIN itemTypes t ON t.itemTypeID=i.itemTypeID WHERE t.typeName IN ('attachment','note','annotation') {filter} {library_filter}");
    let mut query = conn.prepare(&sql).map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| IntegrationError::Database(e.to_string()))?;
    for row in rows {
        let (key, entity) = match row {
            Ok(value) => value,
            Err(_) => { issues.push(ZoteroIssue::new("failed", "child", "", "", "无法读取子条目键或类型")); continue; }
        };
        if !loaded.contains(key.as_str()) && !failed_keys.contains(&key) {
            issues.push(ZoteroIssue::new("skipped", &entity, &key, "", "独立条目、父条目缺失或未能转换"));
        }
    }
    Ok(())
}

/// 读取单条目的作者名列表。
pub(super) fn load_item_creators(conn: &Connection, item_id: i64) -> Result<Vec<litboard_protocol::CreatorSnapshot>, IntegrationError> {
    let mode = library::optional_column(conn, "creators", "c", "fieldMode", "0");
    let has_role = table_exists(conn, "creatorTypes") && library::has_column(conn, "itemCreators", "creatorTypeID");
    let (role, join) = if has_role { ("COALESCE(ct.creatorType,'other')", "LEFT JOIN creatorTypes ct ON ct.creatorTypeID=ic.creatorTypeID") } else { ("'author'", "") };
    let sql = format!("SELECT c.firstName, c.lastName, {mode}, {role} FROM itemCreators ic JOIN creators c ON c.creatorID=ic.creatorID {join} WHERE ic.itemID=?1 ORDER BY ic.orderIndex");
    let mut stmt = conn.prepare(&sql)
        .map_err(|e| IntegrationError::Database(e.to_string()))?;
    let rows = stmt.query_map([item_id], |r| {
        let first = r.get::<_, Option<String>>(0)?.unwrap_or_default();
        let last = r.get::<_, Option<String>>(1)?.unwrap_or_default();
        let mode = r.get::<_, Option<i64>>(2)?.unwrap_or_default();
        let (family, given, name) = if mode == 1 { (String::new(), String::new(), last) } else { (last, first, String::new()) };
        let role: String = r.get(3)?;
        let creator_type = match role.as_str() { "author" | "editor" | "translator" => role, _ => "other".into() };
        Ok(litboard_protocol::CreatorSnapshot { creator_type, family, given, name })
    }).map_err(|e| IntegrationError::Database(e.to_string()))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| IntegrationError::Database(e.to_string()))
}
