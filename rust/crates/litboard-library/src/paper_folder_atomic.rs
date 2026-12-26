//! 原子保存新目录与一篇文献的归属，并登记一次撤销。

use super::{DirtyTracker, WorkspaceService, merge_receipt_signatures};
use litboard_db::{DbError, SaveConflict, WorkspaceDelta};
use litboard_model::{FolderSnapshot, PaperSnapshot};

impl WorkspaceService {
    /// 仅在目录和文献同时写入后更新内存与历史。
    pub fn create_assigned_folder(&mut self, folder: FolderSnapshot, mut paper: PaperSnapshot) -> Result<(), DbError> {
        if !self.workspace.papers.iter().any(|row| row.id == paper.id && row.deleted_at.is_none()) {
            return Err(DbError::Io("文献已不存在或已进入回收站".into()));
        }
        if !folder.parent_id.is_empty()
            && !self.workspace.folders.iter().any(|f| f.id == folder.parent_id && f.deleted_at.is_none())
        {
            return Err(DbError::Conflict(vec![SaveConflict {
                collection: "folders", id: folder.parent_id,
            }]));
        }
        if self.needs_folder_assign_flush(&folder, &paper) {
            self.save_incremental()?.into_result()?;
        }
        paper.folder_ids.push(folder.id.clone());
        paper.updated_at = folder.updated_at;
        self.apply_assigned_folder(folder, paper)
    }

    /// 归一化目录与文献后原子提交，失败时完整回滚。
    fn apply_assigned_folder(&mut self, folder: FolderSnapshot, paper: PaperSnapshot) -> Result<(), DbError> {
        let previous = std::mem::take(&mut self.dirty);
        let fresh = self.fresh_pdf_sources.clone();
        self.begin_history_group();
        self.upsert_folder(folder);
        self.upsert_paper(paper);
        let delta = self.dirty.build_delta(&self.workspace);
        let result = if self.assigned_folder_disjoint(&previous) {
            self.commit_assigned_folder_delta(&delta)
        } else {
            Err(DbError::Io("相关文献或目录已有尚未提交的更改".into()))
        };
        if result.is_ok() {
            self.finish_history_group("create_assigned_folder");
        } else {
            self.rollback_history_group();
            self.fresh_pdf_sources = fresh;
        }
        self.dirty = previous;
        result
    }

    /// 核对目标文献、目录或全库是否有待提交改动。
    fn needs_folder_assign_flush(&self, folder: &FolderSnapshot, paper: &PaperSnapshot) -> bool {
        self.dirty.full_dirty
            || self.dirty.papers.contains(paper.id.as_str())
            || self.dirty.folders.contains(&folder.id)
            || (!folder.parent_id.is_empty() && self.dirty.folders.contains(&folder.parent_id))
    }

    /// 确认本次归一化产生的变动与既有脏标记互不重叠。
    fn assigned_folder_disjoint(&self, previous: &DirtyTracker) -> bool {
        previous.papers.is_disjoint(&self.dirty.papers)
            && previous.folders.is_disjoint(&self.dirty.folders)
            && previous.notes.is_disjoint(&self.dirty.notes)
    }

    /// 写入目录归属事务并同步基线签名与变更记录。
    fn commit_assigned_folder_delta(&mut self, delta: &WorkspaceDelta) -> Result<(), DbError> {
        let db = self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))?;
        let receipt = db.save_folder_assignment(delta, &self.base_signatures)?;
        self.changes.capture(&receipt);
        merge_receipt_signatures(&mut self.base_signatures, &receipt);
        Ok(())
    }
}
