//! 模型可见的调研目录只读查询、统计与选中文献读取。

#[path = "catalog_guard.rs"]
mod guard;
#[path = "catalog_rows.rs"]
mod rows;
#[path = "catalog_stats.rs"]
mod stats;
#[path = "catalog_selection.rs"]
mod selection;
pub use selection::{CatalogSelection, MAX_EXPORT_IDS};

use crate::{ResearchDb, ResearchError};
use litboard_net::CancelToken;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::{Duration, Instant};

/// 仅由宿主已打开的 research.db 派生的查询连接。
pub struct CatalogReader {
    conn: Connection,
    cancel: CancelToken,
    deadline: Instant,
}

/// 上限低于助手默认 12000 字符的工具输出预算，保证 JSON 完整。
pub const CATALOG_OUTPUT_BYTES: usize = 11_500;
/// 单页最大行数。
pub const CATALOG_MAX_ROWS: usize = 200;
/// 查询输入 SQL 的最大 UTF-8 字节数。
pub const CATALOG_SQL_BYTES: usize = 16_384;
/// 避免无界分页跳过数据。
pub const CATALOG_MAX_OFFSET: usize = 20_000;
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
const PROGRESS_INTERVAL: i32 = 1000;
const MAX_PROGRESS_CALLS: usize = 4000;

impl ResearchDb {
    /// 使用当前 research.db 路径打开独立只读连接，模型无法提供文件名。
    pub fn catalog_reader(&self, cancel: &CancelToken) -> Result<CatalogReader, ResearchError> {
        let path = self.connection().path().filter(|path| !path.is_empty())
            .ok_or_else(|| invalid("调研目录工具需要已打开的磁盘 research.db"))?;
        let path = Path::new(path);
        verify_research_path(path)?;
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        CatalogReader::new(conn, cancel)
    }
}

/// 确认调研库路径为无重解析点的普通文件。
fn verify_research_path(path: &Path) -> Result<(), ResearchError> {
    if path.file_name().and_then(|p| p.to_str()) != Some("research.db") {
        return Err(invalid("仅允许访问当前 research.db"));
    }
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() { return Err(invalid("research.db 不是普通文件")); }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return Err(invalid("research.db 含重解析点")); }
    }
    Ok(())
}

impl CatalogReader {
    /// 初始化只读目录连接及执行预算和文本函数。
    fn new(mut conn: Connection, cancel: &CancelToken) -> Result<Self, ResearchError> {
        if cancel.is_cancelled() { return Err(invalid("调研目录查询已取消")); }
        if !conn.is_readonly("main")? { return Err(invalid("调研目录连接必须只读")); }
        guard::configure(&conn)?;
        let deadline = Instant::now() + QUERY_TIMEOUT;
        let token = cancel.clone();
        let mut calls = 0;
        conn.progress_handler(PROGRESS_INTERVAL, Some(move || {
            calls += 1;
            calls > MAX_PROGRESS_CALLS || token.is_cancelled() || Instant::now() >= deadline
        }))?;
        guard::register_text_functions(&conn, cancel, deadline)?;
        Ok(Self { conn, cancel: cancel.clone(), deadline })
    }

    /// 检查取消和墙钟预算，覆盖结果编码与文献逐条读取。
    pub(super) fn check(&self) -> Result<(), ResearchError> {
        if self.cancel.is_cancelled() { return Err(invalid("调研目录操作已取消")); }
        if Instant::now() >= self.deadline { return Err(invalid("调研目录查询超过时间预算，请缩小条件")); }
        Ok(())
    }

    /// 单条只读 SQL 查询。偏移量相对于 SQL 返回的完整结果集。
    pub fn query(&mut self, sql: &str, limit: usize, offset: usize) -> Result<serde_json::Value, ResearchError> {
        if sql.is_empty() || sql.len() > CATALOG_SQL_BYTES { return Err(invalid("SQL 为空或超出长度预算")); }
        if !(1..=CATALOG_MAX_ROWS).contains(&limit) || offset > CATALOG_MAX_OFFSET {
            return Err(invalid("limit 须为 1–200，offset 须为 0–20000"));
        }
        self.check()?;
        let executing = guard::install(&mut self.conn)?;
        let result = guard::prepare(&self.conn, sql).and_then(|prepared| {
            executing.store(true, std::sync::atomic::Ordering::Relaxed);
            rows::page(prepared, limit, offset, &self.cancel, self.deadline)
        });
        // 独立连接复用时后续可信统计与选择读取均不留上次授权器。
        self.conn.authorizer(None::<fn(rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization>)?;
        result.map_err(|error| match &error {
            ResearchError::Sqlite(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::AuthorizationForStatementDenied) => invalid("只读授权器拒绝该表、列、函数或操作"),
            ResearchError::Sqlite(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) => invalid("查询被取消或超出时间/指令预算，请缩小条件"),
            _ => error,
        })
    }
}

/// 构造调研目录输入错误。
pub(super) fn invalid(reason: impl Into<String>) -> ResearchError {
    ResearchError::InvalidInput(reason.into())
}
