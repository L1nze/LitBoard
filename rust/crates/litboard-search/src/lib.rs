//! 全文与元数据检索引擎：复用 SQLite FTS5 trigram、gzipped pdf_text、CJK 回退扫描与续读分页。

#![forbid(unsafe_code)]

mod fold;
mod fts_anchor;
mod matcher;
mod metadata;
mod query;
mod query_sql;
mod range;
mod storage;

pub use matcher::{FulltextMatcher, MatchMode, fold_text, has_cjk_char, has_cjk_pages};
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
use std::sync::Mutex;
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

/// 封装 SQLite 连接的全文索引存储与查询服务。
pub struct FulltextStore {
    conn: Connection,
    read_only: bool,
}

impl FulltextStore {
    /// 创建内存 SQLite 全文索引实例并初始化完整表结构（测试与独立检索用）。
    pub fn open_in_memory() -> Result<Self, SearchError> {
        let conn = Connection::open_in_memory()?;
        init_fulltext_schema(&conn)?;
        Ok(Self {
            conn,
            read_only: false,
        })
    }

    /// 包装已有 SQLite 连接并指定只读/读写模式。
    pub fn from_connection(conn: Connection, read_only: bool) -> Self {
        Self { conn, read_only }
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

    /// 将 OCR 批次载荷写入全文索引（沿用冻结附件身份与 `method='ocr'`）。
    pub fn write_ocr_payload(&self, payload: &OcrFulltextPayload) -> Result<usize, SearchError> {
        let entry = FulltextEntry {
            paper_id: payload.identity.paper_id.as_str().to_owned(),
            attachment_id: payload.identity.attachment_id.as_str().to_owned(),
            fingerprint: payload.identity.fingerprint.clone(),
            method: payload.method.clone(),
            pages: payload.pages.clone(),
            updated_at: 0,
        };
        self.put(&entry)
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
