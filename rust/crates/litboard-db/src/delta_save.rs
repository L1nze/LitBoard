//! 普通增量保存与跨实体、跨文件的严格事务入口。

use super::{DbError, LibraryDb, SaveReceipt, WorkspaceDelta, folder_assignment, io, now_ms, pdf_relinks, read_data_version};
use crate::delta::apply_delta_tx;
use litboard_core::WorkspaceSignatures;
use rusqlite::{Connection, TransactionBehavior};
use std::path::Path;

impl LibraryDb {
    /// 按变更集合执行增量写入和冲突检测。
    pub fn save_delta(&mut self, delta: &WorkspaceDelta, base: Option<&WorkspaceSignatures>) -> Result<SaveReceipt, DbError> {
        self.save_delta_inner(delta, base, false, |_| Ok(()), || Ok(()))
    }

    /// 严格增量写入，任一目标冲突时整批回滚。
    pub fn save_delta_strict(&mut self, delta: &WorkspaceDelta, base: &WorkspaceSignatures) -> Result<SaveReceipt, DbError> {
        self.save_delta_inner(delta, Some(base), true, |_| Ok(()), || Ok(()))
    }

    /// 原子提交同一份文献表单影响的实体。
    pub fn save_paper_form(&mut self, paper_id: &str, delta: &WorkspaceDelta, base: &WorkspaceSignatures) -> Result<SaveReceipt, DbError> {
        self.save_delta_inner(delta, Some(base), true, |conn| {
            let active: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM papers WHERE id=?1 AND deleted_at IS NULL)",
                [paper_id], |row| row.get(0),
            ).map_err(io)?;
            if active { Ok(()) } else { Err(io("文献已删除或进入回收站")) }
        }, || Ok(()))
    }

    /// 原子创建目录及其首篇文献归属。
    pub fn save_folder_assignment(&mut self, delta: &WorkspaceDelta, base: &WorkspaceSignatures) -> Result<SaveReceipt, DbError> {
        let ([folder], [paper]) = (delta.folders.as_slice(), delta.papers.as_slice()) else {
            return Err(io("归类必须包含一个新目录和一篇文献"));
        };
        if folder.deleted_at.is_some() || paper.deleted_at.is_some() || !paper.folder_ids.contains(&folder.id)
            || !delta.notes.is_empty() || !delta.removed.is_empty() || !delta.tag_color_records.is_empty()
            || !delta.saved_searches.is_empty() {
            return Err(io("文献归类事务载荷无效"));
        }
        self.save_delta_inner(delta, Some(base), true, |conn| folder_assignment::validate(conn, folder), || Ok(()))
    }

    /// 确认所有目标可写后提交文件名和附件路径。
    pub fn save_pdf_relinks(
        &mut self, delta: &WorkspaceDelta, base: &WorkspaceSignatures,
        paths: &[(&Path, &Path, &str, &str)], finalize: impl FnOnce() -> Result<(), DbError>,
    ) -> Result<SaveReceipt, DbError> {
        self.save_delta_inner(delta, Some(base), true, |conn| pdf_relinks::validate(conn, paths), finalize)
    }

    /// 在写锁下复核旧路径后清理已经迁移的文件。
    pub fn with_pdf_path_lock(
        &mut self, paths: &[(&Path, &Path, &str, &str)], cleanup: impl FnOnce() -> Result<(), DbError>,
    ) -> Result<(), DbError> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
        pdf_relinks::validate(&tx, paths)?;
        cleanup()
    }

    /// 在写锁内检查、保存并执行事务提交前的收尾动作。
    fn save_delta_inner(
        &mut self, delta: &WorkspaceDelta, base: Option<&WorkspaceSignatures>, strict: bool,
        validate: impl FnOnce(&Connection) -> Result<(), DbError>, finalize: impl FnOnce() -> Result<(), DbError>,
    ) -> Result<SaveReceipt, DbError> {
        if delta.is_empty() { return Ok(SaveReceipt::default()); }
        let mut rcpt = SaveReceipt::default();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(io)?;
        validate(&tx)?;
        let ver = read_data_version(&tx)?;
        let mut cached = match self.signatures_cache.take() {
            Some((v, sigs)) if v == ver => sigs,
            _ => crate::load_signatures(&tx)?,
        };
        apply_delta_tx(&tx, delta, base, Some(&mut cached), &mut rcpt, now_ms())?;
        rcpt.check_deletions()?;
        if strict && !rcpt.conflicts.is_empty() { return rcpt.into_result(); }
        finalize()?;
        tx.commit().map_err(io)?;
        self.commit_revision += 1;
        self.signatures_cache = Some((ver, cached));
        Ok(rcpt)
    }
}
