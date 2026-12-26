//! 一次保存目录、软删除与回收站墓碑，避免失败时局部应用。

use super::{Patch, WorkspaceService, merge_receipt_signatures, put};
use litboard_core::UndoStack;
use litboard_db::{DbError, WorkspaceDelta};
use litboard_model::{NoteSnapshot, PaperSnapshot, WorkspaceSnapshot, normalize_paper};
use std::collections::{BTreeSet, HashSet};

impl WorkspaceService {
    /// 复核原生选择器冻结的已保存目录。
    pub fn has_committed_folder(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.db_ref()?.load_state()?.folders.iter().any(|f| f.id == id && f.deleted_at.is_none()))
    }

    /// 原子软删除活跃文献并提交数据库，失败时保持内存与历史不变。
    pub fn soft_delete_papers_committed(&mut self, ids: &[&str], now: i64) -> Result<usize, DbError> {
        let targets: HashSet<&str> = ids.iter().copied().collect();
        if targets.is_empty() { return Ok(0); }
        let matched: Vec<String> = self.workspace.papers.iter()
            .filter(|p| p.deleted_at.is_none() && targets.contains(p.id.as_str()))
            .map(|p| p.id.to_string()).collect();
        if matched.is_empty() { return Ok(0); }
        if self.dirty.full_dirty || matched.iter().any(|id| self.dirty.papers.contains(id)) {
            self.save_incremental()?.into_result()?;
        }
        let (delta, patch) = self.build_soft_delete_delta(&matched, now);
        let count = delta.papers.len();
        if count == 0 { return Ok(0); }
        let db = self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))?;
        let receipt = db.save_delta_strict(&delta, &self.base_signatures)?;
        for paper in delta.papers { put(&mut self.workspace.papers, paper, |p| p.id.as_str()); }
        patch.record("soft_delete_paper", self);
        self.changes.capture(&receipt);
        merge_receipt_signatures(&mut self.base_signatures, &receipt);
        Ok(count)
    }

    /// 构造待提交的软删除增量和对应撤销补丁。
    fn build_soft_delete_delta(&self, ids: &[String], now: i64) -> (WorkspaceDelta, Patch) {
        let targets: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut delta = WorkspaceDelta::default();
        let mut patch = Patch::default();
        for paper in self.workspace.papers.iter().filter(|p| p.deleted_at.is_none() && targets.contains(p.id.as_str())) {
            patch.papers.push((paper.id.to_string(), Some(paper.clone())));
            let mut deleted = paper.clone();
            deleted.deleted_at = Some(now);
            deleted.updated_at = now;
            delta.papers.push(deleted);
        }
        (delta, patch)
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
    pub fn save_trash_marks(&mut self, mut papers: Vec<PaperSnapshot>, notes: Vec<NoteSnapshot>, irreversible: bool) -> Result<(), DbError> {
        if papers.is_empty() && notes.is_empty() { return Ok(()); }
        if self.trash_targets_dirty(&papers, &notes) {
            self.save_incremental()?.into_result()?;
        }
        for paper in &mut papers { normalize_paper(paper); }
        let delta = WorkspaceDelta { papers, notes, ..Default::default() };
        let db = self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))?;
        let receipt = db.save_delta_strict(&delta, &self.base_signatures)?;
        for paper in delta.papers { put(&mut self.workspace.papers, paper, |p| p.id.as_str()); }
        for note in delta.notes { put(&mut self.workspace.notes, note, |n| &n.id); }
        self.changes.capture(&receipt);
        merge_receipt_signatures(&mut self.base_signatures, &receipt);
        if irreversible {
            self.undo = UndoStack::default();
            self.fresh_pdf_sources.clear();
        }
        Ok(())
    }

    /// 检查本次回收站目标实体或全库是否存在未提交改动。
    fn trash_targets_dirty(&self, papers: &[PaperSnapshot], notes: &[NoteSnapshot]) -> bool {
        self.dirty.full_dirty
            || papers.iter().any(|p| self.dirty.papers.contains(p.id.as_str()))
            || notes.iter().any(|n| self.dirty.notes.contains(&n.id))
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
