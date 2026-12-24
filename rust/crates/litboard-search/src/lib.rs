//! 全文与元数据检索引擎：复用 SQLite FTS5 trigram、gzipped pdf_text、CJK 回退扫描与续读分页。

#![forbid(unsafe_code)]

mod auto_saved;
mod fold;
mod file_pattern;
mod fts_anchor;
mod fts_write;
mod matcher;
mod metadata;
mod query;
mod query_sql;
mod range;
mod storage;

pub use auto_saved::{AutoIndexGuard, AutoIndexOutcome, SavedAttachmentIdentity};
pub use matcher::{FulltextMatcher, MatchMode, fold_text, has_cjk_char, has_cjk_pages};
pub use file_pattern::FilePattern;
pub use metadata::{MetadataCandidate, MetadataSearchHit, search_metadata};
pub use query::{
    FulltextHit, FulltextSearchOptions, FulltextSearchResult, FulltextSnippet, fill_snippets,
    search_fulltext,
};
pub use range::{
    DEFAULT_RANGE_CAP_CHARS, FulltextPageSlice, FulltextRangeOptions, FulltextRangeResult,
    MIN_RANGE_CAP_CHARS,
};
pub use storage::{
    FulltextCoverage, FulltextEntry, FulltextRecord, FulltextStats, init_fulltext_schema,
    pack_pages, unpack_pages,
};

use litboard_ocr::{OcrError, OcrFulltextPayload, OcrIndexWriteback};
use rusqlite::Connection;
use std::sync::{Arc, Mutex};
use thiserror::Error;

/// 全文索引存储与查询错误。
#[derive(Debug, Error)]
pub enum SearchError {
    /// SQLite 查询或写入失败。
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Gzip 压缩或解压失败。
    #[error("compression error: {0}")]
    Compression(String),
    /// JSON 编解码失败。
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    /// 无效参数或只读库禁止写入。
    #[error("invalid search argument: {0}")]
    InvalidArgument(String),
}

/// 全文索引条目的轻量元数据（不解压正文 BLOB）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FulltextEntryMeta {
    /// 已存储指纹。
    pub fingerprint: String,
    /// 提取方式（如 `extract` / `epub` / `ocr`）。
    pub method: String,
    /// 是否含非空正文数据。
    pub has_pages: bool,
}

/// 封装 SQLite 连接的全文索引存储与查询服务。
pub struct FulltextStore {
    conn: Connection,
    read_only: bool,
    connection_identity: Arc<()>,
}

impl FulltextStore {
    /// 读写已迁移的主库，拒绝创建空库。
    pub fn open_library(dir: &std::path::Path) -> Result<Self, SearchError> {
        let conn = Connection::open_with_flags(
            dir.join("litboard.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.prepare("SELECT attachment_id, has_cjk, pages FROM pdf_text LIMIT 0")?;
        conn.prepare("SELECT attachment_id, page, text FROM pdf_fts LIMIT 0")?;
        Ok(Self::from_connection(conn, false))
    }
    /// 创建内存 SQLite 全文索引实例并初始化完整表结构（测试与独立检索用）。
    pub fn open_in_memory() -> Result<Self, SearchError> {
        let conn = Connection::open_in_memory()?;
        init_fulltext_schema(&conn)?;
        Ok(Self::from_connection(conn, false))
    }

    /// 包装已有 SQLite 连接并指定只读/读写模式。
    pub fn from_connection(conn: Connection, read_only: bool) -> Self {
        Self { conn, read_only, connection_identity: Arc::new(()) }
    }

    /// 返回底层只读连接引用。
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// 写入或覆盖单个附件的全文页数组与 FTS5 索引。
    pub fn put(&self, entry: &FulltextEntry) -> Result<usize, SearchError> {
        if self.read_only {
            return Err(SearchError::InvalidArgument(
                "cannot write to read-only fulltext store".to_owned(),
            ));
        }
        storage::put_fulltext(&self.conn, entry)
    }

    /// 读取单个附件的完整全文记录（严格按 `(paper_id, attachment_id)` 隔离）。
    pub fn get(
        &self,
        paper_id: &str,
        attachment_id: &str,
        legacy_fallback: bool,
    ) -> Result<Option<FulltextRecord>, SearchError> {
        storage::get_fulltext(&self.conn, paper_id, attachment_id, legacy_fallback)
    }

    /// 按 1 基页区间与 `from_char` 续读语义读取分页文本。
    pub fn get_range(
        &self,
        paper_id: &str,
        attachment_id: &str,
        options: FulltextRangeOptions,
    ) -> Result<Option<FulltextRangeResult>, SearchError> {
        range::get_range(&self.conn, paper_id, attachment_id, options)
    }

    /// 轻量查询单条全文索引指纹与提取方式（不解压正文）。
    pub fn entry_meta(&self, paper_id: &str, attachment_id: &str) -> Result<Option<FulltextEntryMeta>, SearchError> {
        use rusqlite::OptionalExtension;
        let row = self.conn.query_row(
            "SELECT COALESCE(fingerprint, ''), COALESCE(method, ''), COALESCE(LENGTH(pages), 0) > 2
             FROM pdf_text WHERE paper_id = ?1 AND attachment_id = ?2",
            rusqlite::params![paper_id, attachment_id],
            |r| Ok(FulltextEntryMeta { fingerprint: r.get(0)?, method: r.get(1)?, has_pages: r.get(2)? }),
        ).optional()?;
        Ok(row)
    }

    /// 失效指定文献或附件的全文索引。
    pub fn invalidate(&self, paper_id: &str, attachment_id: Option<&str>) -> Result<(), SearchError> {
        if self.read_only {
            return Err(SearchError::InvalidArgument(
                "cannot invalidate read-only fulltext store".to_owned(),
            ));
        }
        storage::invalidate(&self.conn, paper_id, attachment_id)
    }

    /// 清空全部全文索引并重建 FTS5 虚表回收空间。
    pub fn clear(&self) -> Result<(), SearchError> {
        if self.read_only {
            return Err(SearchError::InvalidArgument(
                "cannot clear read-only fulltext store".to_owned(),
            ));
        }
        storage::clear(&self.conn)
    }

    /// 查询索引条目数与压缩字节总量。
    pub fn stats(&self) -> Result<FulltextStats, SearchError> {
        storage::stats(&self.conn)
    }

    /// 统计索引覆盖率（排除已删文献与 `method='snapshot'`）。
    pub fn coverage(&self) -> Result<FulltextCoverage, SearchError> {
        storage::coverage(&self.conn)
    }

    /// 执行跨库全文检索（自动区分 FTS5 trigram 与 CJK/短词回退扫描）。
    pub fn search(
        &self,
        query: &str,
        options: FulltextSearchOptions,
    ) -> Result<FulltextSearchResult, SearchError> {
        search_fulltext(&self.conn, self.read_only, query, options)
    }

    /// 为调用方筛选后的命中按需回填高亮片段。
    pub fn fill_snippets(
        &self,
        query: &str,
        mode: MatchMode,
        hits: &mut [FulltextHit],
    ) -> Result<(), SearchError> {
        fill_snippets(&self.conn, self.read_only, query, mode, hits)
    }

    /// 在同一事务内保留未识别的旧页。
    pub fn merge_ocr_batch(
        &self, batch: &litboard_ocr::OcrBatchResult, total: usize, primary: bool,
        token: &litboard_ocr::OcrCancelToken, now: i64,
    ) -> Result<usize, SearchError> {
        if self.read_only { return Err(SearchError::InvalidArgument("只读全文库".into())); }
        if batch.cancelled || token.is_cancelled() { return Ok(0); }
        let id = &batch.identity;
        let (pid, att) = (id.paper_id.as_str(), id.attachment_id.as_str());
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)?;
        let old = self.get(pid, att, primary)?.map(|r| r.pages).unwrap_or_default();
        let recognized = batch.pages.iter().filter(|(_, s)| !s.trim().is_empty())
            .map(|(&p, s)| (p, s.clone())).collect::<std::collections::BTreeMap<_, _>>();
        if recognized.is_empty() { return Ok(0); }
        let pages = litboard_ocr::merge_ocr_into_pages(&old, total, &recognized);
        let indexed = storage::write_pages(&tx, &FulltextEntry {
            paper_id: pid.to_owned(), attachment_id: att.to_owned(), fingerprint: id.fingerprint.clone(),
            pages, method: "ocr".into(), updated_at: now,
        })?;
        if token.is_cancelled() { return Ok(0); }
        tx.commit()?;
        Ok(indexed)
    }

    /// 沿用冻结身份合并识别结果。
    pub fn write_ocr_payload(&self, payload: &OcrFulltextPayload) -> Result<usize, SearchError> {
        self.write_ocr_payload_at(payload, 0)
    }

    /// 空白结果不得覆盖已有页文本。
    pub fn write_ocr_payload_at(&self, payload: &OcrFulltextPayload, now: i64) -> Result<usize, SearchError> {
        let batch = litboard_ocr::OcrBatchResult {
            identity: payload.identity.clone(), cancelled: false,
            pages: payload.pages.iter().cloned().enumerate().collect(),
        };
        self.merge_ocr_batch(&batch, payload.pages.len(), false, &litboard_ocr::OcrCancelToken::new(), now)
    }
}

/// 线程安全的全文存储适配器，实现 `litboard_ocr::OcrIndexWriteback`。
pub struct SharedFulltextStore {
    inner: Mutex<FulltextStore>,
}

impl SharedFulltextStore {
    /// 包装 `FulltextStore` 供后台 OCR 线程安全回写。
    pub fn new(store: FulltextStore) -> Self {
        Self {
            inner: Mutex::new(store),
        }
    }

    /// 在锁保护下访问内部 `FulltextStore`。
    pub fn with_store<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&FulltextStore) -> R,
    {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }
}

impl OcrIndexWriteback for SharedFulltextStore {
    fn write_ocr_fulltext(&self, payload: &OcrFulltextPayload) -> Result<(), OcrError> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .write_ocr_payload(payload)
            .map(|_| ())
            .map_err(|e| OcrError::Writeback(e.to_string()))
    }
}
