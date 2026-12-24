//! 原子保存新目录与一篇文献的归属，并登记一次撤销。

use super::{WorkspaceService, merge_receipt_signatures};
use litboard_db::{DbError, WorkspaceDelta};
use litboard_model::{FolderSnapshot, PaperSnapshot};

impl WorkspaceService {
    /// 仅在目录和文献同时写入后更新内存与历史。
    pub fn create_assigned_folder(&mut self, folder: FolderSnapshot, mut paper: PaperSnapshot) -> Result<(), DbError> {
        if !self.workspace.papers.iter().any(|row| row.id == paper.id && row.deleted_at.is_none()) {
            return Err(DbError::Io("文献已不存在或已进入回收站".into()));
        }
        paper.folder_ids.push(folder.id.clone());
        paper.updated_at = folder.updated_at;
        let delta = WorkspaceDelta { folders: vec![folder.clone()], papers: vec![paper.clone()], ..Default::default() };
        let db = self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))?;
        let receipt = db.save_folder_assignment(&delta, &self.base_signatures)?;
        self.begin_history_group();
        let (folder_id, paper_id) = (folder.id.clone(), paper.id.to_string());
        self.upsert_folder(folder);
        self.upsert_paper(paper);
        self.finish_history_group("create_assigned_folder");
        self.dirty.folders.remove(&folder_id);
        self.dirty.papers.remove(&paper_id);
        self.changes.capture(&receipt);
        merge_receipt_signatures(&mut self.base_signatures, &receipt);
        Ok(())
    }
}
