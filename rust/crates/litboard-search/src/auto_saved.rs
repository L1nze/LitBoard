//! 自动全文补齐的冻结附件身份与事务级写入守卫。
use crate::{FulltextEntry, FulltextStore, SearchError, storage};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::sync::Arc;

/// 已由正式主库提交的附件身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedAttachmentIdentity {
    /// 所属文献。
    pub paper_id: String,
    /// 附件 ID。
    pub attachment_id: String,
    /// PDF 或 EPUB 类型。
    pub kind: String,
    /// 已提交的本地路径。
    pub path: String,
    /// 已提交的原始指纹（旧记录允许为空）。
    pub fingerprint: String,
    /// 添加时刻，防止旧任务覆盖重新添加的附件。
    pub added_at: i64,
}

/// 捕获同一 SQLite 连接的数据库版本，跨抽取阶段传递。
pub struct AutoIndexGuard {
    identity: SavedAttachmentIdentity,
    data_version: i64,
    path: String,
    connection_identity: Arc<()>,
}

/// 自动索引提交结果，供后台任务决定是否重新准备一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoIndexOutcome {
    /// 已原子提交正文和检索记录。
    Written,
    /// 取消、换库、目标已改变或已有索引。
    Skipped,
    /// 其它连接修改了数据库，身份与既有正文检查仍通过。
    /// 旧抽取结果已丢弃，调用方至多再开启一次新守卫并重新校验、抽取文件。
    RetryFresh,
}

impl FulltextStore {
    /// 抽取前验证目标仍已提交并且没有需要保留的旧索引。
    pub fn begin_auto_index(&self, identity: SavedAttachmentIdentity) -> Result<Option<AutoIndexGuard>, SearchError> {
        if self.read_only { return Err(SearchError::InvalidArgument("只读全文库".into())); }
        let Some(path) = self.conn.path().filter(|path| !path.is_empty()) else { return Ok(None) };
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if !current_attachment(&tx, &identity)? || existing_content(&tx, &identity)? { return Ok(None); }
        let data_version = database_version(&tx)?;
        let guard = AutoIndexGuard { identity, data_version, path: path.to_owned(), connection_identity: self.connection_identity.clone() };
        tx.commit()?;
        Ok(Some(guard))
    }

    /// 在同一写事务内复核数据库版本、身份和 OCR，取消则回滚。
    pub fn commit_auto_index(&self, guard: AutoIndexGuard, entry: &FulltextEntry, cancelled: impl Fn() -> bool) -> Result<bool, SearchError> {
        Ok(self.commit_auto_index_with_outcome(guard, entry, cancelled)? == AutoIndexOutcome::Written)
    }

    /// 保留原有写入守卫，并向调用方报告需要从头准备的版本冲突。
    pub fn commit_auto_index_with_outcome(&self, guard: AutoIndexGuard, entry: &FulltextEntry, cancelled: impl Fn() -> bool) -> Result<AutoIndexOutcome, SearchError> {
        if self.read_only { return Err(SearchError::InvalidArgument("只读全文库".into())); }
        if cancelled() || !Arc::ptr_eq(&self.connection_identity, &guard.connection_identity)
            || self.conn.path() != Some(guard.path.as_str()) || !entry_matches(&guard.identity, entry) {
            return Ok(AutoIndexOutcome::Skipped);
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if !current_attachment(&tx, &guard.identity)? || existing_content(&tx, &guard.identity)? || cancelled() {
            return Ok(AutoIndexOutcome::Skipped);
        }
        if database_version(&tx)? != guard.data_version {
            return Ok(AutoIndexOutcome::RetryFresh);
        }
        storage::write_pages(&tx, entry)?;
        if cancelled() { return Ok(AutoIndexOutcome::Skipped); }
        tx.commit()?;
        Ok(AutoIndexOutcome::Written)
    }
}

/// 读取SQLite连接感知的数据库数据版本。
fn database_version(conn: &Connection) -> Result<i64, SearchError> {
    Ok(conn.query_row("PRAGMA data_version", [], |row| row.get(0))?)
}

/// 核对已提交附件身份并确认所属文献未删除。
fn current_attachment(conn: &Connection, id: &SavedAttachmentIdentity) -> Result<bool, SearchError> {
    let found = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM attachments a JOIN papers p ON p.id=a.paper_id
         WHERE p.deleted_at IS NULL AND a.paper_id=?1 AND a.id=?2 AND a.kind=?3 AND a.path=?4
         AND lower(trim(COALESCE(a.fingerprint,'')))=lower(trim(?5)) AND COALESCE(a.added_at,0)=?6)",
        params![id.paper_id, id.attachment_id, id.kind, id.path, id.fingerprint, id.added_at], |row| row.get(0),
    )?;
    Ok(found)
}

/// 旧主附件空 ID 索引只保护主 PDF/EPUB，不妨碍其它附件补齐。
fn existing_content(conn: &Connection, id: &SavedAttachmentIdentity) -> Result<bool, SearchError> {
    if protected_record(conn, &id.paper_id, &id.attachment_id)? { return Ok(true); }
    let primary: Option<String> = conn.query_row(
        "SELECT id FROM attachments WHERE paper_id=?1 AND kind IN ('pdf','epub')
         ORDER BY CASE kind WHEN 'pdf' THEN 0 ELSE 1 END, rowid LIMIT 1",
        [&id.paper_id], |row| row.get(0),
    ).optional()?;
    if primary.as_deref() == Some(&id.attachment_id) { return protected_record(conn, &id.paper_id, ""); }
    Ok(false)
}

/// 有既存正文 BLOB 或 OCR 时直接跳过，避免在写锁内解压大索引。
fn protected_record(conn: &Connection, paper_id: &str, attachment_id: &str) -> Result<bool, SearchError> {
    let protected = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pdf_text WHERE paper_id=?1 AND attachment_id=?2
         AND (lower(COALESCE(method,''))='ocr' OR COALESCE(LENGTH(pages),0)>2))",
        params![paper_id, attachment_id], |row| row.get(0),
    )?;
    Ok(protected)
}

/// 核验抽取结果的附件归属、方法、指纹及有效正文。
fn entry_matches(id: &SavedAttachmentIdentity, entry: &FulltextEntry) -> bool {
    id.paper_id == entry.paper_id && id.attachment_id == entry.attachment_id
        && matches!((id.kind.as_str(), entry.method.as_str()), ("pdf", "extract") | ("epub", "epub"))
        && entry.fingerprint.len() == 64 && entry.fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
        && (id.fingerprint.trim().is_empty() || id.fingerprint.trim().eq_ignore_ascii_case(&entry.fingerprint))
        && entry.pages.iter().any(|page| !page.trim().is_empty())
}
