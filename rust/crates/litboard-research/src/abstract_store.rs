//! 摘要回填身份快照、原子索引更新和批量尝试调度。

use crate::{ResearchDb, ResearchError, normalize::{normalize_doi, openalex_work_id}};
use crate::db_ops::{now_ms, rebuild_fts_with_fulltext, resolve_redirect};
use crate::db_write::upsert_provenance;
use litboard_net::CancelToken;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

#[derive(PartialEq, Eq)]
struct AbstractRow {
    id: String,
    doi: String,
    abstract_text: String,
    created_at: i64,
}

/// 联网前记录匹配行的身份和原始摘要。
pub struct AbstractTarget {
    /// 规范化的 DOI；无 DOI 的题录返回空字符串。
    pub doi: String,
    rows: Vec<AbstractRow>,
}

impl AbstractTarget {
    /// 按单一题录解析时的真实存活编号。
    pub fn work_id(&self) -> Option<&str> { self.rows.first().map(|row| row.id.as_str()) }

    /// 快照内已有摘要，缺摘要补全不必发起网络请求。
    pub fn has_abstract(&self) -> bool { self.rows.iter().any(|row| !row.abstract_text.trim().is_empty()) }
}

/// 已实际提交的摘要回填计数。
#[derive(Default)]
pub struct AbstractWriteReceipt {
    /// 已更新的调研题录数。
    pub updated: usize,
    /// 已有摘要或内容一致的题录数。
    pub preserved: usize,
    /// 联网期间身份或摘要发生变化的题录数。
    pub conflicts: usize,
}

impl ResearchDb {
    /// 解析 work ID（含 OpenAlex URL 和合并别名）或 DOI，只记录现存题录。
    pub fn abstract_target(&self, value: &str, by_id: bool, update: bool) -> Result<Option<AbstractTarget>, ResearchError> {
        let conn = self.connection();
        if by_id {
            let oa = openalex_work_id(value);
            let id = resolve_redirect(conn, if oa.is_empty() { value } else { &oa })?;
            return Ok(read_row(conn, &id)?.map(|row| AbstractTarget {
                doi: normalize_doi(&row.doi), rows: if update { vec![row] } else { vec![] },
            }));
        }
        let doi = normalize_doi(value);
        if doi.is_empty() { return Ok(None); }
        let rows = if update { read_doi_rows(conn, &doi)? } else { vec![] };
        Ok(Some(AbstractTarget { doi, rows }))
    }

    /// Elsevier 工具保留现有入口和来源语义。
    pub fn store_elsevier_abstract(&mut self, target: &AbstractTarget, text: &str, overwrite: bool, cancel: &CancelToken) -> Result<AbstractWriteReceipt, ResearchError> {
        self.store_abstract(target, text, "elsevier", overwrite, cancel)
    }

    /// 写入前在同一事务内核对快照，保护并发编辑、重定向及已存在的摘要。
    pub fn store_abstract(&mut self, target: &AbstractTarget, text: &str, source: &str, overwrite: bool, cancel: &CancelToken) -> Result<AbstractWriteReceipt, ResearchError> {
        let mut receipt = AbstractWriteReceipt::default();
        if text.trim().is_empty() || target.doi.is_empty() || target.rows.is_empty() { return Ok(receipt); }
        check_cancel(cancel)?;
        let tx = Transaction::new_unchecked(self.connection(), TransactionBehavior::Immediate)?;
        for row in &target.rows {
            check_cancel(cancel)?;
            if normalize_doi(&row.doi) != target.doi { receipt.conflicts += 1; continue; }
            apply_row(&tx, row, text, source, overwrite, &mut receipt)?;
        }
        check_cancel(cancel)?;
        tx.commit()?;
        Ok(receipt)
    }

    /// 按最早尝试时间选择缺摘要题录。
    pub fn abstract_backfill_targets(&mut self, limit: usize) -> Result<Vec<AbstractTarget>, ResearchError> {
        let tx = Transaction::new_unchecked(self.connection(), TransactionBehavior::Immediate)?;
        init_attempts(&tx)?;
        let rows = pending_rows(&tx, limit.min(300))?;
        tx.commit()?;
        Ok(rows.into_iter().map(|row| AbstractTarget {doi:normalize_doi(&row.doi),rows:vec![row]}).collect())
    }

    /// 在真正准备请求时登记一次尝试，防止失败批次长期占用扫描前列。
    pub fn mark_abstract_attempt(&mut self, target: &AbstractTarget, cancel: &CancelToken) -> Result<bool, ResearchError> {
        check_cancel(cancel)?;
        let Some(row) = target.rows.first() else { return Ok(false); };
        let tx = Transaction::new_unchecked(self.connection(), TransactionBehavior::Immediate)?;
        if resolve_redirect(&tx, &row.id)? != row.id || read_row(&tx, &row.id)?.as_ref() != Some(row) || !row.abstract_text.trim().is_empty() { return Ok(false); }
        init_attempts(&tx)?;
        tx.execute("INSERT INTO abstract_backfill_attempts(work_id,doi,created_at,attempted_at) VALUES(?1,?2,?3,?4)
            ON CONFLICT(work_id) DO UPDATE SET doi=excluded.doi,created_at=excluded.created_at,attempted_at=excluded.attempted_at",
            params![row.id,row.doi,row.created_at,now_ms()])?;
        check_cancel(cancel)?;
        tx.commit()?;
        Ok(true)
    }
}

/// 将数据库行映射为摘要题录快照。
fn map_row(row: &Row<'_>) -> rusqlite::Result<AbstractRow> {
    Ok(AbstractRow { id: row.get(0)?, doi: row.get(1)?, abstract_text: row.get(2)?, created_at: row.get(3)? })
}

/// 按题录编号读取摘要及身份快照。
fn read_row(conn: &Connection, id: &str) -> Result<Option<AbstractRow>, ResearchError> {
    Ok(conn.query_row("SELECT id,COALESCE(doi,''),COALESCE(abstract,''),created_at FROM works WHERE id=?1", [id], map_row).optional()?)
}

/// 查询同一 DOI 的题录并限制匹配数量。
fn read_doi_rows(conn: &Connection, doi: &str) -> Result<Vec<AbstractRow>, ResearchError> {
    let mut stmt = conn.prepare("SELECT id,COALESCE(doi,''),COALESCE(abstract,''),created_at FROM works WHERE doi=?1 ORDER BY id LIMIT 26")?;
    let rows = stmt.query_map([doi], map_row)?.collect::<Result<Vec<_>,_>>()?;
    if rows.len() > 25 { return Err(ResearchError::InvalidInput("同一 DOI 匹配过多题录，请按 work_id 回填".into())); }
    Ok(rows)
}

/// 核对题录快照后更新摘要、来源和全文索引。
fn apply_row(conn: &Connection, old: &AbstractRow, text: &str, source: &str, overwrite: bool, receipt: &mut AbstractWriteReceipt) -> Result<(), ResearchError> {
    if resolve_redirect(conn, &old.id)? != old.id || read_row(conn, &old.id)?.as_ref() != Some(old) {
        receipt.conflicts += 1;
        return Ok(());
    }
    if (!overwrite && !old.abstract_text.trim().is_empty()) || old.abstract_text == text {
        receipt.preserved += 1;
        return Ok(());
    }
    let now = now_ms();
    conn.execute("UPDATE works SET abstract=?1,updated_at=?2 WHERE id=?3", params![text, now, old.id])?;
    upsert_provenance(conn, &old.id, "abstract", source, now)?;
    rebuild_fts_with_fulltext(conn, &old.id)?;
    receipt.updated += 1;
    Ok(())
}

/// 初始化摘要回填尝试记录表。
fn init_attempts(conn: &Connection) -> Result<(), ResearchError> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS abstract_backfill_attempts(
        work_id TEXT PRIMARY KEY, doi TEXT NOT NULL, created_at INTEGER NOT NULL, attempted_at INTEGER NOT NULL)")?;
    Ok(())
}

/// 按尝试时间及被引量选择缺摘要题录。
fn pending_rows(conn: &Connection, limit: usize) -> Result<Vec<AbstractRow>, ResearchError> {
    const WHITESPACE: &str = " \t\n\r\u{b}\u{c}\u{85}\u{a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}";
    let mut stmt = conn.prepare("SELECT w.id,COALESCE(w.doi,''),COALESCE(w.abstract,''),w.created_at FROM works w
        LEFT JOIN abstract_backfill_attempts a ON a.work_id=w.id AND a.doi=w.doi AND a.created_at=w.created_at
        WHERE trim(COALESCE(w.doi,''),?1)<>'' AND trim(COALESCE(w.abstract,''),?1)=''
        ORDER BY COALESCE(a.attempted_at,0),w.cited_by DESC,w.id")?;
    let mut rows = Vec::new();
    for row in stmt.query_map([WHITESPACE],map_row)? {
        if rows.len() >= limit { break; }
        let row = row?;
        let doi = normalize_doi(&row.doi);
        if !doi.is_empty() && doi.len()<=512 && !doi.chars().any(char::is_control) { rows.push(row); }
    }
    Ok(rows)
}

/// 检查摘要回填是否已取消。
fn check_cancel(cancel: &CancelToken) -> Result<(), ResearchError> {
    cancel.check().map_err(|_| ResearchError::InvalidInput("摘要回填已取消".into()))
}
