//! SQLite 全文索引的只读访问，兼容旧式空附件键。

use super::{IndexedAttachment, SqliteLibraryStore, decode_pages_blob};
use crate::McpError;
use litboard_search::{FulltextSearchOptions, FulltextSearchResult, MatchMode, search_fulltext};
use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, Row};
use std::collections::BTreeSet;

impl SqliteLibraryStore {
    /// 对支持 FTS 的库使用现有的有限候选核验。
    pub(super) fn read_fts(&self, query: &str, mode: MatchMode) -> Result<Option<FulltextSearchResult>, McpError> {
        if !self.has_table("pdf_fts") || !self.has_column("papers", "deleted_at")? {
            return Ok(None);
        }
        let options = FulltextSearchOptions { match_mode: mode, defer_snippets: true, attachment_id: None };
        search_fulltext(&self.conn, true, query, options).map(Some).map_err(storage_error)
    }

    /// 顺序读取正文，一次只保留一个附件。
    pub(super) fn visit_pages(&self, visit: &mut dyn FnMut(IndexedAttachment)) -> Result<(), McpError> {
        if !self.has_table("pdf_text") {
            return Ok(());
        }
        let attachment = self.attachment_key()?;
        let mut stmt = self.conn.prepare(&format!("SELECT paper_id, {attachment}, pages FROM pdf_text")).map_err(storage_error)?;
        let mut rows = stmt.query([]).map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            if let Ok(pages) = decode_pages_blob(page_bytes(row, 2).map_err(storage_error)?) {
                visit((row.get(0).map_err(storage_error)?, row.get(1).map_err(storage_error)?, pages));
            }
        }
        Ok(())
    }

    /// 统计活文献的正文行，不解压全文。
    pub(super) fn count_indexed_rows(&self, active: &BTreeSet<&str>) -> Result<usize, McpError> {
        if !self.has_table("pdf_text") {
            return Ok(0);
        }
        let filter = if self.has_column("pdf_text", "method")? { " WHERE IFNULL(method, '') <> 'snapshot'" } else { "" };
        let mut stmt = self.conn.prepare(&format!("SELECT paper_id FROM pdf_text{filter}")).map_err(storage_error)?;
        let mut rows = stmt.query([]).map_err(storage_error)?;
        let mut count = 0;
        while let Some(row) = rows.next().map_err(storage_error)? {
            let id: String = row.get(0).map_err(storage_error)?;
            count += usize::from(active.contains(id.as_str()));
        }
        Ok(count)
    }

    /// 精确读取指定附件，允许主 PDF 回退旧空键。
    pub(super) fn read_indexed(&self, paper: &str, attachment: &str, fallback: bool) -> Result<Option<Vec<String>>, McpError> {
        if !self.has_table("pdf_text") {
            return Ok(None);
        }
        let key = self.attachment_key()?;
        let mut stmt =
            self.conn.prepare(&format!("SELECT pages FROM pdf_text WHERE paper_id=?1 AND {key}=?2")).map_err(storage_error)?;
        let mut read =
            |attachment| stmt.query_row([paper, attachment], |row| Ok(page_bytes(row, 0)?.to_vec())).optional().map_err(storage_error);
        let mut blob = read(attachment)?;
        if blob.is_none() && !attachment.is_empty() && fallback {
            blob = read("")?;
        }
        blob.as_deref().map(decode_pages_blob).transpose()
    }

    /// 识别旧表中隐含的空附件键。
    fn attachment_key(&self) -> Result<&'static str, McpError> {
        Ok(if self.has_column("pdf_text", "attachment_id")? { "COALESCE(attachment_id, '')" } else { "''" })
    }

    /// 检查兼容读取所依赖的表列。
    fn has_column(&self, table: &str, column: &str) -> Result<bool, McpError> {
        self.conn
            .query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)", [table, column], |r| r.get(0))
            .map_err(storage_error)
    }
}

/// 读取压缩 BLOB 或历史 JSON TEXT。
fn page_bytes<'a>(row: &'a Row<'_>, index: usize) -> rusqlite::Result<&'a [u8]> {
    Ok(match row.get_ref(index)? {
        ValueRef::Blob(bytes) | ValueRef::Text(bytes) => bytes,
        _ => &[],
    })
}

/// 转换底层只读索引错误。
fn storage_error(error: impl std::fmt::Display) -> McpError {
    McpError::Storage(error.to_string())
}
