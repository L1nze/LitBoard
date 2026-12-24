//! 单篇 PDF 的自动在读提交及内存投影。

use crate::{WorkspaceService, merge_receipt_signatures};
use litboard_core::entity_signature;
use litboard_db::DbError;

impl WorkspaceService {
    /// 自动更新阅读状态，保留待保存编辑及历史。
    pub fn mark_pdf_reading(&mut self, id: &str, attachment_id: &str, at: i64) -> Result<bool, DbError> {
        let Some(paper) = self.workspace.papers.iter().find(|p| p.id.as_str() == id && p.status == "unread" && p.deleted_at.is_none()) else { return Ok(false) };
        if self.dirty.papers.contains(id) || self.base_signatures.papers.get(id) != Some(&entity_signature(paper)) {
            return Ok(false);
        }
        let db = self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))?;
        let Some((saved, receipt)) = db.mark_pdf_reading(paper, attachment_id, at)? else { return Ok(false) };
        if let Some(paper) = self.workspace.papers.iter_mut().find(|p| p.id == saved.id) {
            paper.status = saved.status;
            paper.updated_at = saved.updated_at;
            paper.last_read_at = paper.last_read_at.max(saved.last_read_at);
        }
        self.fresh_pdf_sources.remove(id);
        self.changes.capture(&receipt);
        merge_receipt_signatures(&mut self.base_signatures, &receipt);
        Ok(true)
    }
}
