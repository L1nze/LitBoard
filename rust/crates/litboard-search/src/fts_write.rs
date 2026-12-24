//! FTS5 内部内容表的归属索引；正文增删仍由虚表维护倒排索引。

use crate::{FulltextEntry, SearchError};
use rusqlite::{Connection, params};

const ENSURE_OWNER_INDEX: &str = "CREATE INDEX IF NOT EXISTS idx_pdf_fts_content_owner
    ON pdf_fts_content(c0, c1)";
const DELETE_OWNED_PAGES: &str = "DELETE FROM pdf_fts WHERE rowid IN (
    SELECT id FROM pdf_fts_content WHERE c0 = ?1 AND c1 = ?2
) AND paper_id = ?1 AND attachment_id = ?2";

/// 在写事务内惰性建立内容表索引并清理同归属的所有页（包括没有正文记录的残留）。
pub(crate) fn replace_fts(tx: &Connection, entry: &FulltextEntry, pages: &[String]) -> Result<(), SearchError> {
    // FTS5 自有内容表的 id/c0/c1 分别为 rowid/paper_id/attachment_id。
    // 额外 B-tree 由 SQLite 自身维护，兼容其它连接、旧版写入和重建虚表。
    tx.execute(ENSURE_OWNER_INDEX, [])?;
    tx.execute(DELETE_OWNED_PAGES, params![entry.paper_id, entry.attachment_id])?;
    let mut stmt = tx.prepare(
        "INSERT INTO pdf_fts(paper_id, attachment_id, page, text) VALUES(?1, ?2, ?3, ?4)",
    )?;
    for (idx, text) in pages.iter().enumerate() {
        if !text.is_empty() {
            stmt.execute(params![entry.paper_id, entry.attachment_id, idx as i64, text])?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "fts_write_tests.rs"]
mod tests;
