//! 显式 PDF 正文获取：联网和解析在锁外，缓存与 FTS 一次提交。

use super::LiveDiscoveryClient;
use crate::acquisition::{PdfAccess, acquire_pdf};
use crate::db_ops::{now_ms, rebuild_fts_with_fulltext};
use crate::{ResearchDb, ResearchError, ResearchWork, SharedResearchDb, openalex_work_id};
use litboard_net::{CancelToken, HttpClient};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use std::sync::Arc;

/// 与已有正文写入入口相同的 Unicode 字符上限。
pub const MAX_CACHED_CHARS: usize = 400_000;

#[derive(Clone)]
pub(super) struct PdfFetch {
    http: Arc<dyn HttpClient>,
    access: PdfAccess,
}

#[derive(PartialEq, Eq)]
struct Target {
    work: ResearchWork,
    created_at: i64,
    updated_at: i64,
}

impl LiveDiscoveryClient {
    /// 注入安全单跳 PDF HTTP 客户端及宿主凭据，默认不允许正文下载。
    pub fn with_pdf_fetch(mut self, http: Arc<dyn HttpClient>, access: PdfAccess) -> Self {
        self.pdf_fetch = Some(PdfFetch { http, access });
        self
    }

    /// 是否由宿主启用显式 PDF 正文获取。
    pub fn pdf_fetch_enabled(&self) -> bool { self.pdf_fetch.is_some() }

    /// 经宿主审批后获取已存在且缺正文的文献，由调用方使用本地 PDF 解析器提取文字。
    /// 返回 true 仅表示本次实际提交了正文；不会覆盖已有缓存。
    pub fn fetch_pdf_text<F>(&self, db: &SharedResearchDb, work_id: &str, cancel: &CancelToken, extract: F) -> Result<bool, ResearchError>
    where F: FnOnce(&[u8], &CancelToken) -> Result<String, ResearchError>,
    {
        let Some(fetch) = &self.pdf_fetch else { return Ok(false) };
        check_cancel(cancel)?;
        let normalized = openalex_work_id(work_id);
        let requested = if normalized.is_empty() { work_id } else { &normalized };
        let Some(target) = db.with_db(|d| snapshot(d, requested))? else { return Ok(false) };
        let pdf = acquire_pdf(fetch.http.as_ref(), &target.work, &fetch.access, cancel)?;
        check_cancel(cancel)?;
        let text: String = extract(&pdf.bytes, cancel)?.chars().take(MAX_CACHED_CHARS).collect();
        check_cancel(cancel)?;
        if text.trim().is_empty() { return Err(ResearchError::WebFetchBlocked("PDF 无可提取文字".into())); }
        db.with_db_mut(|d| commit(d, requested, &target, &text, cancel))
    }
}

/// 在读事务内取得缺正文题录的一致性快照。
fn snapshot(db: &ResearchDb, id: &str) -> Result<Option<Target>, ResearchError> {
    let tx = Transaction::new_unchecked(db.connection(), TransactionBehavior::Deferred)?;
    let target = read_target(db, id)?;
    tx.commit()?;
    Ok(target)
}

/// 读取缺正文题录及创建和更新时间。
fn read_target(db: &ResearchDb, id: &str) -> Result<Option<Target>, ResearchError> {
    let Some(work) = db.get_works(&[id.to_owned()])?.pop() else { return Ok(None) };
    let times = db.connection().query_row(
        "SELECT created_at, updated_at FROM works WHERE id=?1
         AND NOT EXISTS (SELECT 1 FROM works_fulltext WHERE work_id=?1)",
        [&work.id], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    Ok(times.map(|(created_at, updated_at)| Target { work, created_at, updated_at }))
}

/// 核对快照后原子提交正文缓存及全文索引。
fn commit(db: &ResearchDb, requested: &str, target: &Target, text: &str, cancel: &CancelToken) -> Result<bool, ResearchError> {
    check_cancel(cancel)?;
    let tx = Transaction::new_unchecked(db.connection(), TransactionBehavior::Immediate)?;
    if read_target(db, requested)?.as_ref() != Some(target) { return Ok(false); }
    let id = &target.work.id;
    tx.execute("INSERT INTO works_fulltext(work_id,content,chars,fetched_at) VALUES(?1,?2,?3,?4)",
        params![id, text, text.chars().count() as i64, now_ms()])?;
    rebuild_fts_with_fulltext(&tx, id)?;
    check_cancel(cancel)?;
    tx.commit()?;
    Ok(true)
}

/// 检查正文获取取消状态并转换错误。
fn check_cancel(cancel: &CancelToken) -> Result<(), ResearchError> {
    cancel.check().map_err(|_| ResearchError::InvalidInput("正文获取已取消".into()))
}
