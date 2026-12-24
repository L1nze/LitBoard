//! Zotero 附件、批注及子笔记的逐项读取。
use super::*;

/// 读取挂在指定文献键下的附件列表。
pub(super) fn load_item_attachments(conn: &Connection, id: i64, parent_key: &str, issues: &mut Vec<ZoteroIssue>) -> Result<Vec<ZoteroRawAttachment>, IntegrationError> {
    let mode = library::optional_column(conn, "itemAttachments", "ia", "linkMode", "0");
    let sql = format!("SELECT a.key, ia.contentType, ia.path, {mode}, (SELECT v.value FROM itemData d JOIN fields f ON d.fieldID=f.fieldID JOIN itemDataValues v ON d.valueID=v.valueID WHERE d.itemID=a.itemID AND f.fieldName='url' LIMIT 1) FROM itemAttachments ia \
        JOIN items a ON a.itemID=ia.itemID WHERE ia.parentItemID=?1 OR (ia.itemID=?1 AND ia.parentItemID IS NULL)");
    read_child_rows(conn, &sql, id, "attachment", parent_key, issues, |r, key| {
            let mode = r.get::<_, Option<i64>>(3)?.unwrap_or_default();
            let mime = r.get::<_, Option<String>>(1)?.unwrap_or_default();
            let raw_path = r.get::<_, Option<String>>(2)?.unwrap_or_default();
            if mode == 3 {
                let url = r.get::<_, Option<String>>(4)?.unwrap_or_default();
                return Ok(ZoteroRawAttachment { zotero_key: key, kind: "link".into(), file_name: String::new(), source_path: url });
            }
            let file_name = raw_path.strip_prefix("storage:").unwrap_or(&raw_path).to_owned();
            let lower = file_name.to_ascii_lowercase();
            let kind = if mime.contains("pdf") || lower.ends_with(".pdf") { "pdf" }
                else if mime.contains("epub") || lower.ends_with(".epub") { "epub" }
                else if mime == "text/html" && mode == 1 { "snapshot" } else { "file" };
            Ok(ZoteroRawAttachment { zotero_key: key, kind: kind.into(), file_name, source_path: raw_path })
        })
}

/// 读取挂在指定文献附件下的批注列表。
pub(super) fn load_item_annotations(conn: &Connection, id: i64, parent_key: &str, issues: &mut Vec<ZoteroIssue>) -> Result<Vec<ZoteroRawAnnotation>, IntegrationError> {
    let pos = library::optional_column(conn, "itemAnnotations", "ia", "position", "NULL");
    let image = library::optional_column(conn, "itemAnnotations", "ia", "imageRelPath", "NULL");
    let sql = format!("SELECT an.key, att.key, CAST(ia.type AS TEXT), ia.color, ia.text, ia.comment, CAST(ia.pageLabel AS TEXT), {pos}, {image} FROM itemAnnotations ia \
         JOIN items an ON an.itemID=ia.itemID JOIN items att ON att.itemID=ia.parentItemID \
         JOIN itemAttachments a ON a.itemID=att.itemID WHERE a.parentItemID=?1 OR (a.itemID=?1 AND a.parentItemID IS NULL)");
    read_child_rows(conn, &sql, id, "annotation", parent_key, issues, |r, key| {
            let page_idx = r.get::<_, Option<String>>(6)?.and_then(|s| s.parse::<i64>().ok()).filter(|n| *n > 0).map(|n| n - 1);
            Ok(ZoteroRawAnnotation {
                zotero_key: key, parent_attachment_key: r.get(1)?,
                kind: r.get::<_, Option<String>>(2)?.unwrap_or_else(|| "highlight".into()),
                color: r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "#ffd400".into()),
                text: r.get::<_, Option<String>>(4)?.unwrap_or_default(), comment: r.get::<_, Option<String>>(5)?.unwrap_or_default(), page_index: page_idx,
                position: r.get::<_, Option<String>>(7)?.unwrap_or_default(), image_path: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                ..Default::default()
            })
        })
}

/// 读取挂在指定文献下的子笔记列表。
pub(super) fn load_item_notes(conn: &Connection, id: i64, parent_key: &str, issues: &mut Vec<ZoteroIssue>) -> Result<Vec<ZoteroRawNote>, IntegrationError> {
    read_child_rows(conn, "SELECT n.key, ino.title, ino.note FROM itemNotes ino JOIN items n ON n.itemID=ino.itemID \
        WHERE ino.parentItemID=?1", id, "note", parent_key, issues, decode_note)
}

/// 读取个人库独立笔记，排除已删除记录。
pub(super) fn load_topic_notes(conn: &Connection, lib_id: i64, deleted: &std::collections::BTreeSet<String>, issues: &mut Vec<ZoteroIssue>) -> Vec<ZoteroRawNote> {
    if !table_exists(conn, "itemNotes") { return Vec::new(); }
    let library = library::personal_filter(conn, "n", lib_id);
    let sql = format!("SELECT n.key, ino.title, ino.note FROM itemNotes ino JOIN items n ON n.itemID=ino.itemID \
        WHERE ino.parentItemID IS NULL AND n.itemID>?1 {library}");
    let mut notes = read_child(read_child_rows(conn, &sql, 0, "note", "", issues, decode_note), "note", "", issues);
    notes.retain(|n| !deleted.contains(&n.zotero_key));
    notes
}

/// 保留源笔记标题及 HTML。
fn decode_note(r: &rusqlite::Row<'_>, key: String) -> rusqlite::Result<ZoteroRawNote> {
    Ok(ZoteroRawNote { zotero_key: key, title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        content: r.get::<_, Option<String>>(2)?.unwrap_or_default(), markdown: false })
}

/// 将纯链接补为 URL，独立附件保留文献入口。
pub(super) fn finish_attachments(item: &mut ZoteroRawItem, issues: &mut Vec<ZoteroIssue>) {
    item.attachments.retain(|asset| {
        if asset.kind != "link" { return true; }
        item.linked_attachment_keys.push(asset.zotero_key.clone());
        let valid = asset.source_path.starts_with("http://") || asset.source_path.starts_with("https://");
        if valid && item.fields.get("url").is_none_or(String::is_empty) {
            item.fields.insert("url".into(), asset.source_path.clone());
        } else {
            issues.push(ZoteroIssue::new("skipped", "attachment", &asset.zotero_key, &item.zotero_key, "纯链接附件 URL 缺失或文献已有链接"));
        }
        false
    });
    if item.item_type == "attachment" && item.title.is_empty() {
        item.title = item.attachments.first().map(|a| a.file_name.replace('\\', "/").rsplit('/').next().unwrap_or_default().to_owned()).unwrap_or_else(|| item.zotero_key.clone());
    }
}
