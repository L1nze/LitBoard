//! 原子保存表单及关联笔记，失败时还原内存暂存值。

use super::{WorkspaceService, merge_receipt_signatures};
use litboard_db::{DbError, WorkspaceDelta};
use litboard_model::{NoteSnapshot, PaperSnapshot};

impl WorkspaceService {
    /// 确认题录及笔记一起提交后才添加撤销记录。
    pub fn save_paper_form(&mut self, paper_id: &str, paper: Option<PaperSnapshot>, note: Option<NoteSnapshot>) -> Result<(), DbError> {
        if paper.is_none() && note.is_none() { return Ok(()); }
        if self.dirty.full_dirty {
            return Err(DbError::Io("文献库已有尚未提交的批量修改".into()));
        }
        let previous = std::mem::take(&mut self.dirty);
        let fresh = self.fresh_pdf_sources.clone();
        self.begin_history_group();
        if let Some(paper) = paper { self.upsert_paper(paper); }
        if let Some(note) = note { self.upsert_note(note); }
        let delta = self.dirty.build_delta(&self.workspace);
        let result = if previous.papers.is_disjoint(&self.dirty.papers) && previous.notes.is_disjoint(&self.dirty.notes) {
            self.commit_paper_form_delta(paper_id, &delta)
        } else {
            Err(DbError::Io("相关文献或笔记已有尚未提交的更改".into()))
        };
        if result.is_ok() {
            self.finish_history_group("edit_paper");
        } else {
            self.rollback_history_group();
            self.fresh_pdf_sources = fresh;
        }
        self.dirty = previous;
        result
    }

    /// 更新已提交签名和后台维护记录。
    fn commit_paper_form_delta(&mut self, id: &str, delta: &WorkspaceDelta) -> Result<(), DbError> {
        let db = self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))?;
        let receipt = db.save_paper_form(id, delta, &self.base_signatures)?.into_result()?;
        self.changes.capture(&receipt);
        merge_receipt_signatures(&mut self.base_signatures, &receipt);
        Ok(())
    }
}
