//! 只在文献写入事务中清理已收敛的重复附件索引。

use crate::read::read_paper_by_id;
use litboard_core::dedupe_import_attachments;
use litboard_model::PaperSnapshot;
use rusqlite::{Connection, params};
use std::collections::HashSet;

/// 先核对旧附件 ID，再复用导入去重规则识别实际被移除的副本。
pub(super) fn prune_merged_indexes(conn: &Connection, paper: &PaperSnapshot) -> Result<(), String> {
    let removed = removed_attachment_ids(conn, paper).map_err(|e| e.to_string())?;
    if removed.is_empty() {
        return Ok(());
    }
    let Some(mut previous) =
        read_paper_by_id(conn, paper.id.as_str()).map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let obsolete = converged_ids(&mut previous, &removed);
    if !obsolete.is_empty() {
        delete_indexes(conn, paper.id.as_str(), &obsolete)?;
    }
    Ok(())
}

/// 普通写入只查询本篇文献的附件主键，避免扫描全文表。
fn removed_attachment_ids(
    conn: &Connection,
    paper: &PaperSnapshot,
) -> rusqlite::Result<Vec<String>> {
    let retained: HashSet<_> = paper.attachments.iter().map(|a| a.id.as_str()).collect();
    let mut stmt = conn.prepare_cached("SELECT id FROM attachments WHERE paper_id = ?1")?;
    let rows = stmt.query_map([paper.id.as_str()], |row| row.get::<_, String>(0))?;
    let mut removed = rows.collect::<Result<Vec<_>, _>>()?;
    removed.retain(|id| !id.is_empty() && !retained.contains(id.as_str()));
    Ok(removed)
}

/// 复用旧快照自身的收敛规则，普通移除和撤销仍沿用原来的索引生命周期。
fn converged_ids<'a>(previous: &mut PaperSnapshot, removed: &'a [String]) -> Vec<&'a str> {
    let original: HashSet<_> = previous
        .attachments
        .iter()
        .map(|a| a.id.as_str().to_owned())
        .collect();
    previous.pdf_annotations.clear();
    dedupe_import_attachments(previous);
    let canonical: HashSet<_> = previous.attachments.iter().map(|a| a.id.as_str()).collect();
    removed
        .iter()
        .map(String::as_str)
        .filter(|id| original.contains(*id) && !canonical.contains(*id))
        .collect()
}

/// 精确按文献和附件 ID 删除两张表，保留历史空 ID 与其他同指纹附件。
fn delete_indexes(conn: &Connection, paper_id: &str, ids: &[&str]) -> Result<(), String> {
    let ids = serde_json::to_string(ids).map_err(|e| e.to_string())?;
    for sql in [
        "DELETE FROM pdf_text WHERE paper_id = ?1 AND attachment_id IN (SELECT value FROM json_each(?2))",
        "DELETE FROM pdf_fts WHERE paper_id = ?1 AND attachment_id IN (SELECT value FROM json_each(?2))",
    ] {
        conn.prepare_cached(sql)
            .map_err(|e| e.to_string())?
            .execute(params![paper_id, &ids])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
