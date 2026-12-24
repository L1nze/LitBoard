//! 一次保存目录和回收站墓碑，避免失败时局部应用。

use super::{Patch, WorkspaceService, put};
use litboard_core::UndoStack;
use litboard_db::DbError;
use litboard_model::{NoteSnapshot, PaperSnapshot, WorkspaceSnapshot};
use std::collections::BTreeSet;

impl WorkspaceService {
    /// 复核原生选择器冻结的已保存目录。
    pub fn has_committed_folder(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.db_ref()?.load_state()?.folders.iter().any(|f| f.id == id && f.deleted_at.is_none()))
    }

    /// 原子删除目录树并记录一次归属撤销。
    pub fn tombstone_folders(&mut self, ids: &BTreeSet<String>, now: i64) -> Result<(), DbError> {
        self.save_incremental()?.into_result()?;
        let mut next = self.workspace.clone();
        let mut patch = Patch::default();
        for folder in next.folders.iter_mut().filter(|f| ids.contains(&f.id) && f.deleted_at.is_none()) {
            patch.folders.push((folder.id.clone(), Some(folder.clone())));
            folder.deleted_at = Some(now);
            folder.updated_at = now;
        }
        if patch.folders.is_empty() { return Ok(()); }
        for paper in next.papers.iter_mut().filter(|p| p.folder_ids.iter().any(|id| ids.contains(id))) {
            patch.papers.push((paper.id.to_string(), Some(paper.clone())));
            paper.folder_ids.retain(|id| !ids.contains(id));
        }
        self.commit_tombstone_snapshot(next)?;
        patch.record("delete_folders", self);
        Ok(())
    }

    /// 持久化回收站标记并清除可复活文献的历史。
    pub fn save_trash_marks(&mut self, papers: Vec<PaperSnapshot>, notes: Vec<NoteSnapshot>, irreversible: bool) -> Result<(), DbError> {
        self.save_incremental()?.into_result()?;
        let mut next = self.workspace.clone();
        for paper in papers { put(&mut next.papers, paper, |p| p.id.as_str()); }
        for note in notes { put(&mut next.notes, note, |n| &n.id); }
        self.commit_tombstone_snapshot(next)?;
        if irreversible {
            self.undo = UndoStack::default();
            self.fresh_pdf_sources.clear();
        }
        Ok(())
    }

    /// 复核整库基线并提交差量，成功后切换内存。
    fn commit_tombstone_snapshot(&mut self, next: WorkspaceSnapshot) -> Result<(), DbError> {
        let base = self.base_signatures.clone();
        let signatures = self.db_mut()?.save_rebased(&next, &base).map_err(|error| match error {
            DbError::Io(reason) if reason == "搬移时库内容已变化，请重新打开后重试" => {
                DbError::Io("LITBOARD_CONFLICT 文献库已变化，请重新打开后重试".into())
            }
            other => other,
        })?;
        self.changes.capture_replacement(&base, &signatures, &self.workspace.papers, &next.papers);
        self.workspace = next;
        self.base_signatures = signatures;
        Ok(())
    }
}
