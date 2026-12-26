//! 在单篇文献的写锁下提交自动阅读状态。

use crate::read::read_paper_by_id;
use crate::{DbError, LibraryDb, SaveConflict, SaveReceipt, io, read_data_version};
use litboard_core::{entity_sha1_hash, entity_signature};
use litboard_model::{PaperSnapshot, normalize_paper};
use rusqlite::{Connection, TransactionBehavior, params};

impl LibraryDb {
    /// 复核文献基线和附件后仅更新阅读状态。
    pub fn mark_pdf_reading(&mut self, expected: &PaperSnapshot, attachment_id: &str, at: i64) -> Result<Option<(PaperSnapshot, SaveReceipt)>, DbError> {
        let id = expected.id.as_str();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
        let Some(mut disk) = read_paper_by_id(&tx, id)? else { return Ok(None) };
        normalize_paper(&mut disk);
        let version = read_data_version(&tx)?;
        if !self.signatures_cache.as_ref().is_some_and(|(v, _)| *v == version) {
            self.signatures_cache = Some((version, crate::load_signatures(&tx)?));
        }
        let cached = self.signatures_cache.as_ref().and_then(|(_, sigs)| sigs.papers.get(id));
        verify_reading_base(expected, &disk, cached.map(String::as_str))?;
        if disk.deleted_at.is_some() || disk.status != "unread"
            || !disk.attachments.iter().any(|a| a.id.as_str() == attachment_id && a.kind == "pdf")
        { return Ok(None); }
        let mut paper = expected.clone();
        paper.status = "reading".into();
        paper.updated_at = at.max(disk.updated_at.saturating_add(1));
        paper.last_read_at = paper.last_read_at.max(disk.last_read_at);
        if !write_reading_status(&tx, &paper)? { return Ok(None); }
        tx.commit().map_err(io)?;
        self.commit_revision += 1;
        let receipt = reading_receipt(id, &paper);
        if let Some((v, sigs)) = &mut self.signatures_cache && *v == version {
            sigs.papers.extend(receipt.signatures.papers.clone());
        }
        Ok(Some((paper, receipt)))
    }
}

/// 内容或编辑时间变化时拒绝旧基线。
fn verify_reading_base(expected: &PaperSnapshot, disk: &PaperSnapshot, cached: Option<&str>) -> Result<(), DbError> {
    let signature = entity_signature(expected);
    let matches = cached.map_or_else(|| entity_signature(disk) == signature, |value| value == signature);
    if matches && (expected.updated_at <= 0 || disk.updated_at == expected.updated_at) { return Ok(()); }
    Err(DbError::Conflict(vec![SaveConflict { collection: "papers", id: expected.id.as_str().into() }]))
}

/// 更新状态列及 JSON，保留子表和阅读时间。
fn write_reading_status(conn: &Connection, paper: &PaperSnapshot) -> Result<bool, DbError> {
    conn.execute(
        "UPDATE papers SET status = 'reading', updated_at = ?2, hash = ?3,
         data = json_set(data, '$.status', 'reading', '$.updatedAt', ?2)
         WHERE id = ?1 AND status = 'unread' AND deleted_at IS NULL",
        params![paper.id.as_str(), paper.updated_at, entity_sha1_hash(paper)],
    ).map(|count| count > 0).map_err(io)
}

/// 自动状态变更沿用文献提交回执。
fn reading_receipt(id: &str, paper: &PaperSnapshot) -> SaveReceipt {
    let mut receipt = SaveReceipt { saved_papers: vec![(id.into(), false)], papers_written: 1, ..Default::default() };
    receipt.signatures.papers.insert(id.into(), entity_signature(paper));
    receipt
}
