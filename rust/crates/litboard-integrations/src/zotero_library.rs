//! Zotero 个人库范围、旧版关系与标签颜色。
use super::*;
use serde_json::Value;

/// 检查源库是否存在可选列。
pub(super) fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    conn.prepare(&format!("PRAGMA table_info({table})")).and_then(|mut q| {
        q.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()
    }).is_ok_and(|cols| cols.iter().any(|c| c == column))
}

/// 兼容缺少可选列的旧库。
pub(super) fn optional_column(conn: &Connection, table: &str, alias: &str, name: &str, fallback: &str) -> String {
    if has_column(conn, table, name) { format!("{alias}.{name}") } else { fallback.into() }
}

/// 优先使用个人库，旧库回退库一。
pub(super) fn personal_library(conn: &Connection) -> i64 {
    let sql = if has_column(conn, "libraries", "libraryType") {
        "SELECT libraryID FROM libraries WHERE libraryType='user' ORDER BY libraryID LIMIT 1"
    } else { "SELECT libraryID FROM libraries WHERE libraryID=1 LIMIT 1" };
    conn.query_row(sql, [], |r| r.get(0)).unwrap_or(1)
}

/// 限制指定条目表别名为个人库。
pub(super) fn personal_filter(conn: &Connection, alias: &str, id: i64) -> String {
    if has_column(conn, "items", "libraryID") { format!("AND {alias}.libraryID={id}") } else { String::new() }
}

/// 解析标签色并保留无法转换的记录。
pub(super) fn load_tag_colors(conn: &Connection, id: i64, issues: &mut Vec<ZoteroIssue>) -> BTreeMap<String, String> {
    let mut colors = BTreeMap::new();
    let mut queries = Vec::new();
    if table_exists(conn, "settings") { queries.push("SELECT value FROM settings WHERE key='tagColors'".into()); }
    if table_exists(conn, "syncedSettings") { queries.push(format!("SELECT value FROM syncedSettings WHERE setting='tagColors' AND libraryID={id}")); }
    for sql in queries { read_colors(conn, &sql, &mut colors, issues); }
    colors
}

/// 逐条读取旧版或现代标签颜色。
fn read_colors(conn: &Connection, sql: &str, colors: &mut BTreeMap<String, String>, issues: &mut Vec<ZoteroIssue>) {
    let Ok(mut q) = conn.prepare(sql) else { return };
    let Ok(rows) = q.query_map([], |r| r.get::<_, String>(0)) else { return };
    for row in rows {
        match row.ok().and_then(|v| serde_json::from_str::<Vec<Value>>(&v).ok()) {
            Some(entries) => for entry in entries {
                if let (Some(tag), Some(color)) = (entry["name"].as_str(), entry["color"].as_str()) { colors.insert(tag.into(), color.into()); }
            },
            None => issues.push(ZoteroIssue::new("unconverted", "tag", "tagColors", "", "无法解析源标签颜色")),
        }
    }
}

/// 读取关系表中的个人库内关联。
pub(super) fn load_relations(conn: &Connection, items: &mut [ZoteroRawItem], issues: &mut Vec<ZoteroIssue>) {
    let keys: BTreeMap<_, _> = items.iter().map(|i| (i.item_id, i.zotero_key.clone())).collect();
    let mut links = Vec::new();
    for sql in ["SELECT itemID, object FROM itemRelations", "SELECT subjectItemID, objectItemID FROM relations", "SELECT subject, object FROM relations"] {
        let Ok(mut q) = conn.prepare(sql) else { continue };
        let Ok(rows) = q.query_map([], |r| Ok((r.get::<_, rusqlite::types::Value>(0)?, r.get::<_, rusqlite::types::Value>(1)?))) else { continue };
        for row in rows.flatten() {
            if let (Some(a), Some(b)) = (relation_key(&row.0, &keys), relation_key(&row.1, &keys)) {
                if a != b { links.push((a, b)); }
            } else { issues.push(ZoteroIssue::new("unconverted", "relation", "", "", "关联目标不在导入批次")); }
        }
    }
    for item in items {
        item.related_keys = links.iter().filter_map(|(a,b)| if a == &item.zotero_key { Some(b.clone()) } else if b == &item.zotero_key { Some(a.clone()) } else { None }).collect();
        item.related_keys.sort();
        item.related_keys.dedup();
    }
}

/// 从关系条目编号或URI获取已知个人库键。
fn relation_key(value: &rusqlite::types::Value, keys: &BTreeMap<i64, String>) -> Option<String> {
    match value {
        rusqlite::types::Value::Integer(id) => keys.get(id).cloned(),
        rusqlite::types::Value::Text(uri) if !uri.contains("/groups/") => {
            let key = uri.trim_end_matches('/').rsplit('/').next()?;
            keys.values().find(|v| v.as_str() == key).cloned()
        }
        _ => None,
    }
}

/// 解码旧版 Extra 内的 LitBoard Markdown。
pub(super) fn legacy_markdown(item: &mut ZoteroRawItem, issues: &mut Vec<ZoteroIssue>) {
    use base64::Engine;
    let Some(extra) = item.fields.get("extra") else { return };
    for line in extra.lines() {
        let Some((name, value)) = line.split_once(':') else { continue };
        if !name.eq_ignore_ascii_case("LitBoard Markdown") { continue; }
        let content = base64::engine::general_purpose::STANDARD.decode(value.trim()).ok().and_then(|b| String::from_utf8(b).ok());
        match content {
            Some(content) if !content.is_empty() => item.notes.push(ZoteroRawNote { zotero_key: format!("{}-extra", item.zotero_key), title: "LitBoard Markdown".into(), content, markdown: true }),
            _ => issues.push(ZoteroIssue::new("unconverted", "note", &item.zotero_key, "", "Extra：旧笔记编码无效")),
        }
        break;
    }
}
