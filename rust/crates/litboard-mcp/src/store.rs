//! MCP 只读存储抽象：支持直接读取 `WorkspaceSnapshot` 或 LitBoard SQLite（含 gzip `pdf_text`）。

use crate::McpError;
use litboard_protocol::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    WorkspaceSnapshot,
};
use miniz_oxide::inflate::decompress_to_vec_with_limit;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// 单个 `pdf_text.pages` 解压后体积上限（64 MiB）。
const MAX_DECOMPRESSED_PAGES_BYTES: usize = 64 * 1024 * 1024;

/// 文献库只读存储接口。
pub trait McpLibraryStore {
    /// 加载当前完整工作区快照。
    fn workspace(&self) -> Result<WorkspaceSnapshot, McpError>;

    /// 读取指定文献与附件的已索引逐页正文列表（0 基页索引）。
    fn indexed_pages(
        &self,
        paper_id: &str,
        attachment_id: &str,
        legacy_fallback: bool,
    ) -> Result<Option<Vec<String>>, McpError>;

    /// 列出所有已索引 `(paper_id, attachment_id, pages)` 供全文检索使用。
    fn all_indexed_pages(&self) -> Result<Vec<(String, String, Vec<String>)>, McpError>;
}

/// 基于内存 `WorkspaceSnapshot` 的只读存储（供嵌入调用与单元测试使用）。
#[derive(Debug, Clone)]
pub struct MemoryLibraryStore {
    workspace: WorkspaceSnapshot,
    pages: BTreeMap<(String, String), Vec<String>>,
}

impl MemoryLibraryStore {
    /// 直接从 `WorkspaceSnapshot` 构造内存只读存储。
    pub fn new(workspace: WorkspaceSnapshot) -> Self {
        Self { workspace, pages: BTreeMap::new() }
    }

    /// 写入某附件的逐页全文索引。
    pub fn with_pages(
        mut self,
        paper_id: impl Into<String>,
        attachment_id: impl Into<String>,
        pages: Vec<String>,
    ) -> Self {
        self.pages.insert((paper_id.into(), attachment_id.into()), pages);
        self
    }
}

impl McpLibraryStore for MemoryLibraryStore {
    fn workspace(&self) -> Result<WorkspaceSnapshot, McpError> {
        Ok(self.workspace.clone())
    }

    fn indexed_pages(
        &self,
        paper_id: &str,
        attachment_id: &str,
        legacy_fallback: bool,
    ) -> Result<Option<Vec<String>>, McpError> {
        if let Some(p) = self.pages.get(&(paper_id.to_owned(), attachment_id.to_owned())) {
            return Ok(Some(p.clone()));
        }
        if legacy_fallback
            && let Some(p) = self.pages.get(&(paper_id.to_owned(), String::new()))
        {
            return Ok(Some(p.clone()));
        }
        Ok(None)
    }

    fn all_indexed_pages(&self) -> Result<Vec<(String, String, Vec<String>)>, McpError> {
        Ok(self
            .pages
            .iter()
            .map(|((pid, aid), p)| (pid.clone(), aid.clone(), p.clone()))
            .collect())
    }
}

/// 直接以只读方式读取 LitBoard SQLite 主库的存储实现。
pub struct SqliteLibraryStore {
    conn: Connection,
}

impl SqliteLibraryStore {
    /// 以只读模式打开磁盘 SQLite 数据库文件（配置忙等待避免并发读锁冲突）。
    pub fn open(path: &Path) -> Result<Self, McpError> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| McpError::Storage(e.to_string()))?;
        conn.busy_timeout(Duration::from_millis(5000))
            .map_err(|e| McpError::Storage(e.to_string()))?;
        Ok(Self { conn })
    }

    /// 包装已有 SQLite 连接（便于内存数据库测试）。
    pub fn from_connection(conn: Connection) -> Self {
        Self { conn }
    }

    fn has_table(&self, name: &str) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
                [name],
                |r| r.get::<_, i64>(0),
            )
            .is_ok()
    }

    fn read_papers(&self) -> Result<Vec<PaperSnapshot>, McpError> {
        let mut stmt = self
            .conn
            .prepare("SELECT data FROM papers")
            .map_err(|e| McpError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| McpError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let raw = row.map_err(|e| McpError::Storage(e.to_string()))?;
            let paper: PaperSnapshot =
                serde_json::from_str(&raw).map_err(|e| McpError::Storage(e.to_string()))?;
            out.push(paper);
        }
        Ok(out)
    }

    fn read_notes(&self) -> Result<Vec<NoteSnapshot>, McpError> {
        if !self.has_table("notes") {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare("SELECT data FROM notes")
            .map_err(|e| McpError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| McpError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let raw = row.map_err(|e| McpError::Storage(e.to_string()))?;
            let note: NoteSnapshot =
                serde_json::from_str(&raw).map_err(|e| McpError::Storage(e.to_string()))?;
            out.push(note);
        }
        Ok(out)
    }

    fn read_folders(&self) -> Result<Vec<FolderSnapshot>, McpError> {
        if !self.has_table("folders") {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, parent_id, sort_index, updated_at, deleted_at FROM folders")
            .map_err(|e| McpError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(FolderSnapshot {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    parent_id: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    sort_index: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                    updated_at: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                    deleted_at: r.get(5)?,
                })
            })
            .map_err(|e| McpError::Storage(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| McpError::Storage(e.to_string()))
    }
}

impl McpLibraryStore for SqliteLibraryStore {
    fn workspace(&self) -> Result<WorkspaceSnapshot, McpError> {
        Ok(WorkspaceSnapshot {
            papers: self.read_papers()?,
            notes: self.read_notes()?,
            folders: self.read_folders()?,
            saved_searches: Vec::<SavedSearchSnapshot>::new(),
            tag_colors: BTreeMap::new(),
            tag_color_records: Vec::<TagColorRecordSnapshot>::new(),
        })
    }

    fn indexed_pages(
        &self,
        paper_id: &str,
        attachment_id: &str,
        legacy_fallback: bool,
    ) -> Result<Option<Vec<String>>, McpError> {
        if !self.has_table("pdf_text") {
            return Ok(None);
        }
        if let Some(blob) = query_pdf_blob(&self.conn, paper_id, attachment_id)? {
            return decode_pages_blob(&blob).map(Some);
        }
        if legacy_fallback
            && let Some(blob) = query_pdf_blob(&self.conn, paper_id, "")?
        {
            return decode_pages_blob(&blob).map(Some);
        }
        Ok(None)
    }

    fn all_indexed_pages(&self) -> Result<Vec<(String, String, Vec<String>)>, McpError> {
        if !self.has_table("pdf_text") {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare("SELECT paper_id, attachment_id, pages FROM pdf_text")
            .map_err(|e| McpError::Storage(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                let bytes = match r.get_ref(2)? {
                    ValueRef::Blob(b) => b.to_vec(),
                    ValueRef::Text(t) => t.to_vec(),
                    _ => Vec::new(),
                };
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, bytes))
            })
            .map_err(|e| McpError::Storage(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            let (pid, aid, blob) = row.map_err(|e| McpError::Storage(e.to_string()))?;
            if let Ok(pages) = decode_pages_blob(&blob) {
                out.push((pid, aid, pages));
            }
        }
        Ok(out)
    }
}

/// 查询 `pdf_text` 表中的原始 `pages`（兼容 BLOB 压缩页与旧版 TEXT 明文 JSON）。
fn query_pdf_blob(conn: &Connection, paper_id: &str, att_id: &str) -> Result<Option<Vec<u8>>, McpError> {
    match conn.query_row(
        "SELECT pages FROM pdf_text WHERE paper_id=?1 AND attachment_id=?2",
        [paper_id, att_id],
        |r| match r.get_ref(0)? {
            ValueRef::Blob(b) => Ok(b.to_vec()),
            ValueRef::Text(t) => Ok(t.to_vec()),
            _ => Ok(Vec::new()),
        },
    ) {
        Ok(blob) => Ok(Some(blob)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(McpError::Storage(e.to_string())),
    }
}

/// 解析 `pdf_text.pages`（兼容 gzip 压缩 JSON 数组与纯 UTF-8 JSON 数组）。
pub fn decode_pages_blob(blob: &[u8]) -> Result<Vec<String>, McpError> {
    let raw = if blob.len() >= 18 && blob[0] == 0x1f && blob[1] == 0x8b {
        decompress_gzip(blob)?
    } else {
        blob.to_vec()
    };
    serde_json::from_slice(&raw).map_err(|e| McpError::Storage(format!("pages JSON 解析失败：{e}")))
}

/// 解析 RFC 1952 gzip 头并用 `miniz_oxide` 受限解压原始 DEFLATE 流。
fn decompress_gzip(blob: &[u8]) -> Result<Vec<u8>, McpError> {
    let flg = blob[3];
    let mut pos = 10usize;
    if flg & 0x04 != 0 && pos + 2 <= blob.len() {
        let xlen = u16::from_le_bytes([blob[pos], blob[pos + 1]]) as usize;
        pos = pos.saturating_add(2 + xlen);
    }
    if flg & 0x08 != 0 {
        while pos < blob.len() && blob[pos] != 0 { pos += 1; }
        pos += 1;
    }
    if flg & 0x10 != 0 {
        while pos < blob.len() && blob[pos] != 0 { pos += 1; }
        pos += 1;
    }
    if flg & 0x02 != 0 {
        pos = pos.saturating_add(2);
    }
    if pos + 8 > blob.len() {
        return Err(McpError::Storage("gzip 头部损坏".into()));
    }
    decompress_to_vec_with_limit(&blob[pos..blob.len() - 8], MAX_DECOMPRESSED_PAGES_BYTES)
        .map_err(|e| McpError::Storage(format!("gzip 解压失败或超限：{e:?}")))
}
