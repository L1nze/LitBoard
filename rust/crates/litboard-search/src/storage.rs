//! SQLite `pdf_text` / `pdf_fts` 持久化、gzip 编解码、失效清理与覆盖率统计。

use crate::SearchError;
use crate::matcher::has_cjk_pages;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

/// 单附件最大索引页数上限。
const MAX_INDEXED_PAGES: usize = 400;
/// 单页最大索引字符数上限。
const MAX_PAGE_CHARS: usize = 200_000;

/// 写入全文索引的输入条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextEntry {
    /// 文献 ID。
    pub paper_id: String,
    /// 附件 ID（旧单附件库可为空串）。
    pub attachment_id: String,
    /// 文件指纹。
    pub fingerprint: String,
    /// 提取方式（如 `mupdf` / `epub` / `ocr` / `snapshot`）。
    pub method: String,
    /// 逐页纯文本数组（0 基下标）。
    pub pages: Vec<String>,
    /// 更新时间戳（毫秒）。
    pub updated_at: i64,
}

/// 从 `pdf_text` 读取的完整全文记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextRecord {
    /// 文献 ID。
    pub paper_id: String,
    /// 附件 ID。
    pub attachment_id: String,
    /// 文件指纹。
    pub fingerprint: String,
    /// 提取方式。
    pub method: String,
    /// 逐页纯文本数组（0 基下标）。
    pub pages: Vec<String>,
}

/// 全文索引存储统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextStats {
    /// 已索引附件条目数。
    pub entries: i64,
    /// `pdf_text.pages` 总字节数。
    pub chars: i64,
}

/// 全文索引覆盖率统计（排除已删文献与 `method='snapshot'`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextCoverage {
    /// 已建正文索引的活跃附件数。
    pub indexed: i64,
    /// 活跃文献中可索引的 PDF/EPUB 附件总数。
    pub attachments: i64,
}

/// 初始化测试与独立运行所需的 `papers` / `attachments` / `pdf_text` / `pdf_fts` 表结构。
pub fn init_fulltext_schema(conn: &Connection) -> Result<(), SearchError> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS papers(
            id TEXT PRIMARY KEY,
            title TEXT,
            deleted_at INTEGER,
            hash TEXT NOT NULL DEFAULT '',
            data TEXT NOT NULL DEFAULT '{}'
        );
        CREATE TABLE IF NOT EXISTS attachments(
            paper_id TEXT NOT NULL,
            id TEXT NOT NULL,
            kind TEXT,
            path TEXT,
            PRIMARY KEY(paper_id, id)
        );
        CREATE TABLE IF NOT EXISTS pdf_text(
            paper_id TEXT NOT NULL,
            attachment_id TEXT NOT NULL DEFAULT '',
            fingerprint TEXT,
            method TEXT,
            pages BLOB,
            updated_at INTEGER,
            has_cjk INTEGER,
            PRIMARY KEY(paper_id, attachment_id)
        );
        CREATE VIRTUAL TABLE IF NOT EXISTS pdf_fts USING fts5(
            paper_id UNINDEXED,
            attachment_id UNINDEXED,
            page UNINDEXED,
            text,
            tokenize='trigram'
        );
        "#,
    )?;
    Ok(())
}

/// 将逐页文本压缩为 gzip(level 1) JSON BLOB（对齐 `electron/db.js`）。
pub fn pack_pages(pages: &[String]) -> Result<Vec<u8>, SearchError> {
    let json = serde_json::to_vec(pages)?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder
        .write_all(&json)
        .map_err(|e| SearchError::Compression(e.to_string()))?;
    encoder
        .finish()
        .map_err(|e| SearchError::Compression(e.to_string()))
}

/// 解压 gzip JSON BLOB 或兼容读取旧版明文 JSON 字符串。
pub fn unpack_pages(raw: &[u8]) -> Result<Vec<String>, SearchError> {
    let json_bytes = if raw.starts_with(&[0x1F, 0x8B]) {
        let mut decoder = GzDecoder::new(raw);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| SearchError::Compression(e.to_string()))?;
        out
    } else {
        raw.to_vec()
    };
    Ok(serde_json::from_slice(&json_bytes)?)
}

/// 从 SQLite `ValueRef`（BLOB 或 TEXT）安全解包页数组。
pub(crate) fn unpack_value_ref(value: ValueRef<'_>) -> Vec<String> {
    match value {
        ValueRef::Blob(b) => unpack_pages(b).unwrap_or_default(),
        ValueRef::Text(t) => unpack_pages(t).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// 事务写入单个附件全文与索引。
pub(crate) fn put_fulltext(conn: &Connection, entry: &FulltextEntry) -> Result<usize, SearchError> {
    let tx = conn.unchecked_transaction()?;
    let count = write_pages(&tx, entry)?;
    tx.commit()?;
    Ok(count)
}

/// 将完整页数组写入当前事务。
pub(crate) fn write_pages(tx: &Connection, entry: &FulltextEntry) -> Result<usize, SearchError> {
    if entry.paper_id.is_empty() {
        return Err(SearchError::InvalidArgument("missing paper_id".to_owned()));
    }
    let limited: Vec<String>;
    let pages = if entry.method == "ocr" { &entry.pages } else {
        limited = entry.pages.iter().take(MAX_INDEXED_PAGES).map(|p| p.chars().take(MAX_PAGE_CHARS).collect()).collect();
        &limited
    };
    let has_cjk = has_cjk_pages(pages);
    let packed = pack_pages(pages)?;
    let method = if entry.method.is_empty() { "mupdf" } else { &entry.method };
    tx.execute(
        "INSERT INTO pdf_text(paper_id, attachment_id, fingerprint, method, pages, has_cjk, updated_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(paper_id, attachment_id) DO UPDATE SET
           fingerprint=excluded.fingerprint, method=excluded.method,
           pages=excluded.pages, has_cjk=excluded.has_cjk, updated_at=excluded.updated_at",
        params![entry.paper_id, entry.attachment_id, entry.fingerprint, method, packed, has_cjk, entry.updated_at],
    )?;
    replace_fts(tx, entry, pages)?;
    Ok(pages.len())
}

/// 与正文同步替换逐页检索记录。
fn replace_fts(tx: &Connection, entry: &FulltextEntry, pages: &[String]) -> Result<(), SearchError> {
    tx.execute(
        "DELETE FROM pdf_fts WHERE paper_id = ?1 AND attachment_id = ?2",
        params![entry.paper_id, entry.attachment_id],
    )?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO pdf_fts(paper_id, attachment_id, page, text) VALUES(?1, ?2, ?3, ?4)",
        )?;
        for (idx, text) in pages.iter().enumerate() {
            if !text.is_empty() {
                stmt.execute(params![entry.paper_id, entry.attachment_id, idx as i64, text])?;
            }
        }
    }
    Ok(())
}

/// 严格读取全文，显式允许时回退旧记录。
pub(crate) fn get_fulltext(
    conn: &Connection, paper_id: &str, attachment_id: &str, legacy_fallback: bool,
) -> Result<Option<FulltextRecord>, SearchError> {
    let mut stmt = conn.prepare(
        "SELECT attachment_id, COALESCE(fingerprint, ''), COALESCE(method, ''), pages
         FROM pdf_text WHERE paper_id = ?1 AND attachment_id = ?2",
    )?;
    let mut read_one = |att: &str| -> Result<Option<FulltextRecord>, SearchError> {
        let row = stmt.query_row(params![paper_id, att], |r| {
            Ok(FulltextRecord {
                paper_id: paper_id.to_owned(), attachment_id: r.get(0)?,
                fingerprint: r.get(1)?, method: r.get(2)?,
                pages: match r.get_ref(3)? {
                    ValueRef::Null => Vec::new(),
                    v => unpack_pages(v.as_bytes()?).map_err(|e| rusqlite::Error::FromSqlConversionFailure(3, v.data_type(), Box::new(e)))?,
                },
            })
        }).optional()?;
        Ok(row)
    };
    if let Some(found) = read_one(attachment_id)? {
        return Ok(Some(found));
    }
    if !attachment_id.is_empty() && legacy_fallback {
        return read_one("");
    }
    Ok(None)
}

/// 删除指定文献或附件的全文与 FTS 记录（单事务原子清理）。
pub(crate) fn invalidate(
    conn: &Connection,
    paper_id: &str,
    attachment_id: Option<&str>,
) -> Result<(), SearchError> {
    let tx = conn.unchecked_transaction()?;
    if let Some(att) = attachment_id.filter(|s| !s.is_empty()) {
        tx.execute(
            "DELETE FROM pdf_text WHERE paper_id = ?1 AND attachment_id = ?2",
            params![paper_id, att],
        )?;
        tx.execute(
            "DELETE FROM pdf_fts WHERE paper_id = ?1 AND attachment_id = ?2",
            params![paper_id, att],
        )?;
    } else {
        tx.execute("DELETE FROM pdf_text WHERE paper_id = ?1", params![paper_id])?;
        tx.execute("DELETE FROM pdf_fts WHERE paper_id = ?1", params![paper_id])?;
    }
    tx.commit()?;
    Ok(())
}

/// 清空全文表并重建 FTS5 虚表（单事务原子重建）。
pub(crate) fn clear(conn: &Connection) -> Result<(), SearchError> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM pdf_text", [])?;
    tx.execute_batch(
        "DROP TABLE IF EXISTS pdf_fts;
         CREATE VIRTUAL TABLE pdf_fts USING fts5(
           paper_id UNINDEXED, attachment_id UNINDEXED, page UNINDEXED, text, tokenize='trigram'
         );",
    )?;
    tx.commit()?;
    Ok(())
}

/// 查询已建索引条目数与存储字节数。
pub(crate) fn stats(conn: &Connection) -> Result<FulltextStats, SearchError> {
    let (entries, chars) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(LENGTH(pages)), 0) FROM pdf_text",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(FulltextStats { entries, chars })
}

/// 统计覆盖率（排除已删文献与 `method='snapshot'`）。
pub(crate) fn coverage(conn: &Connection) -> Result<FulltextCoverage, SearchError> {
    let indexed: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pdf_text t
         JOIN papers p ON p.id = t.paper_id
         WHERE p.deleted_at IS NULL AND IFNULL(t.method, '') <> 'snapshot'",
        [],
        |r| r.get(0),
    )?;
    let attachments: i64 = conn.query_row(
        "SELECT COUNT(*) FROM attachments t
         JOIN papers p ON p.id = t.paper_id
         WHERE p.deleted_at IS NULL AND t.kind IN ('pdf', 'epub') AND IFNULL(t.path, '') <> ''",
        [],
        |r| r.get(0),
    )?;
    Ok(FulltextCoverage {
        indexed,
        attachments,
    })
}
