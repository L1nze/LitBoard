//! 文献库工作区、增量持久化和历史记录。

#![forbid(unsafe_code)]

mod dirty;
mod paper_changes;
mod paper_folder_atomic;
mod paper_form_atomic;
mod pdf_reading_status;
pub use paper_changes::PaperChanges;
#[path = "history.rs"]
mod history;
pub use history::{HistoryReplay, PdfPathMove};
#[path = "relocate.rs"]
mod relocate;
#[path = "fresh_pdf_merge.rs"]
mod fresh_pdf_merge;

use dirty::{
    DirtyTracker, merge_receipt_signatures, normalize_upserted_paper,
    remap_colliding_folders, renormalize_full, sync_tag_colors_projection,
};
use litboard_assets::{SnapshotManifest, create_snapshot, list_snapshots, restore_snapshot};
use litboard_core::{UndoStack, WorkspaceSignatures};
use litboard_db::{DbError, LibraryDb, SaveReceipt};
use litboard_import::{
    BatchImportStats, ZoteroImportStats, add_papers_deduped, import_json,
    import_ris, import_zotero_sqlite, scan_folder,
};
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    WorkspaceSnapshot, normalize_workspace, project_paper_notes,
};
use litboard_query::{QueryContext, matches_query, parse_query};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// 文献库高层工作区服务。
pub struct WorkspaceService {
    config_dir: PathBuf,
    library_dir: PathBuf,
    db: Option<LibraryDb>,
    workspace: WorkspaceSnapshot,
    base_signatures: WorkspaceSignatures,
    dirty: DirtyTracker,
    undo: UndoStack<history::Patch>,
    history_group: Option<history::Patch>,
    fresh_pdf_sources: HashSet<String>,
    changes: PaperChanges,
}

impl WorkspaceService {
    /// 打开工作区并预热签名缓存。
    pub fn open(config_dir: &Path, library_dir: &Path) -> Result<Self, DbError> {
        let mut db = LibraryDb::open(library_dir)?;
        let (workspace, base_signatures) = db.load_state_with_signatures()?;
        Ok(Self {
            config_dir: config_dir.to_path_buf(), library_dir: library_dir.to_path_buf(),
            db: Some(db), workspace, base_signatures, dirty: DirtyTracker::default(),
            undo: UndoStack::default(), history_group: None, fresh_pdf_sources: HashSet::new(),
            changes: PaperChanges::Initial,
        })
    }

    /// 借用已打开的主库。
    fn db_ref(&self) -> Result<&LibraryDb, DbError> {
        self.db.as_ref().ok_or_else(|| DbError::Io("database handle closed".into()))
    }

    /// 借用可写主库。
    fn db_mut(&mut self) -> Result<&mut LibraryDb, DbError> {
        self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))
    }

    /// 返回当前工作区只读视图。
    pub fn workspace(&self) -> &WorkspaceSnapshot { &self.workspace }

    /// 返回上次确认的基线签名表。
    pub fn base_signatures(&self) -> &WorkspaceSignatures { &self.base_signatures }

    /// 返回主库累计提交版本号。
    pub fn commit_revision(&self) -> Result<u64, DbError> { Ok(self.db_ref()?.commit_revision()) }

    /// 返回跨连接数据版本。
    pub fn data_version(&self) -> Result<i64, DbError> { self.db_ref()?.data_version() }

    /// 只验证当前库版本，保留历史记录和索引。
    pub fn verify_sync_base(&self, version: i64) -> Result<(), DbError> {
        if self.has_unsaved_changes() { return Err(DbError::Io("文献库有未保存的更改".into())); }
        self.db_ref()?.verify_sync_base(&self.base_signatures, version)
    }

    /// 判断是否有待重试的本地变更。
    pub fn has_unsaved_changes(&self) -> bool { !self.dirty.is_clean() }

    /// 按查询语法筛选当前未删除文献。
    pub fn search(&self, query: &str) -> Vec<&PaperSnapshot> {
        let ctx = QueryContext { folders: &self.workspace.folders, notes: &self.workspace.notes };
        let parsed = parse_query(query).ok();
        self.workspace.papers.iter().filter(|p| p.deleted_at.is_none()).filter(|p| match &parsed {
            Some(ast) => matches_query(ast, p, &ctx),
            None => p.title.to_lowercase().contains(&query.trim().to_lowercase()),
        }).collect()
    }

    /// 永久删除文献，并使旧会话历史失效。
    pub fn permanent_delete_paper(&mut self, paper_id: &str) -> Result<(), DbError> {
        if !self.workspace.papers.iter().any(|p| p.id.as_str() == paper_id) {
            return Err(DbError::Io("待删除文献不存在".into()));
        }
        self.save_incremental()?.into_result()?;
        let mut delta = litboard_db::WorkspaceDelta::default();
        delta.removed.push(("papers", paper_id.to_owned()));
        for n in self.workspace.notes.iter().filter(|n| n.paper_id == paper_id) {
            delta.removed.push(("notes", n.id.clone()));
        }
        let db = self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))?;
        let rcpt = db.save_delta(&delta, Some(&self.base_signatures))?.into_result()?;
        self.workspace.papers.retain(|p| p.id.as_str() != paper_id);
        self.workspace.notes.retain(|n| n.paper_id != paper_id);
        self.changes.capture(&rcpt);
        litboard_db::forget(&mut self.base_signatures, &rcpt.removed);
        self.undo = UndoStack::default();
        self.fresh_pdf_sources.clear();
        Ok(())
    }

    /// 增量提交，只推进成功保存的实体基线。
    pub fn save_incremental(&mut self) -> Result<SaveReceipt, DbError> {
        if self.dirty.is_clean() { return Ok(SaveReceipt::default()); }
        let db = self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))?;
        let full_dirty = self.dirty.full_dirty;
        let rcpt = if full_dirty {
            renormalize_full(&mut self.workspace, &mut self.dirty);
            db.save_local(&self.workspace, &self.base_signatures)?
        } else {
            let delta = self.dirty.build_delta(&self.workspace);
            db.save_delta(&delta, Some(&self.base_signatures))?
        };
        self.changes.capture(&rcpt);
        merge_receipt_signatures(&mut self.base_signatures, &rcpt);
        self.dirty.clear_committed(&rcpt);
        if full_dirty { self.prune_fresh_pdf_sources(); }
        Ok(rcpt)
    }

    /// 整库替换并清空旧历史。
    pub fn replace_all(&mut self, next: WorkspaceSnapshot) -> Result<(), DbError> {
        let sigs = self.db_mut()?.replace_state(next.clone())?;
        self.changes = PaperChanges::Initial;
        self.workspace = normalize_workspace(next);
        self.base_signatures = sigs;
        self.dirty.clear_all();
        self.undo = UndoStack::default();
        self.fresh_pdf_sources.clear();
        Ok(())
    }

    /// 从磁盘重新加载工作区并清空冲突与本地历史。
    pub fn reload_from_disk(&mut self) -> Result<(), DbError> {
        let (workspace, base_signatures) = self.db_mut()?.load_state_with_signatures()?;
        self.workspace = workspace;
        self.base_signatures = base_signatures;
        self.dirty.clear_all();
        self.undo = UndoStack::default();
        self.history_group = None;
        self.fresh_pdf_sources.clear();
        self.changes = PaperChanges::Initial;
        Ok(())
    }

    /// 单独记录阅读时间，保留现有待保存编辑与撤销记录。
    pub fn record_read_at(&mut self, paper_id: &str, at: i64) -> Result<bool, DbError> {
        let saved = self.db_ref()?.record_read_at(paper_id, at)?;
        if saved && let Some(paper) = self.workspace.papers.iter_mut().find(|p| p.id.as_str() == paper_id) {
            paper.last_read_at = paper.last_read_at.max(Some(at));
        }
        Ok(saved)
    }

    /// 保存附件阅读位置。
    pub fn set_read_position(&self, key: &str, pos: &Value) -> Result<(), DbError> {
        self.db_ref()?.set_setting(key, pos)
    }

    /// 读取附件阅读位置。
    pub fn get_read_position(&self, key: &str) -> Result<Option<Value>, DbError> {
        self.db_ref()?.get_setting(key)
    }

    /// 导入引文文本。
    pub fn import_bibtex_text(&mut self, text: &str) -> BatchImportStats {
        self.import_bibtex_into_folder(text, None)
    }

    /// 导入 BibTeX，新条目和匹配条目均加入有效的目标目录。
    pub fn import_bibtex_into_folder(&mut self, text: &str, folder_id: Option<&str>) -> BatchImportStats {
        let stats = litboard_import::import_bibtex_into_folder(&mut self.workspace, text, folder_id);
        if stats.added > 0 || stats.merged > 0 { self.dirty.mark_full(); }
        stats
    }

    /// 仅追加题录，不接受恢复备份。
    pub fn append_references(&mut self, format: &str, text: &str, folder: Option<&str>)
        -> Result<BatchImportStats, String>
    {
        let stats = litboard_import::import_references_into_folder(&mut self.workspace, format, text, folder)?;
        if stats.added > 0 || stats.merged > 0 { self.dirty.mark_full(); }
        Ok(stats)
    }

    /// 导入 RIS 文本。
    pub fn import_ris_text(&mut self, text: &str) -> BatchImportStats {
        self.dirty.mark_full();
        import_ris(&mut self.workspace, text)
    }

    /// 导入引文或整库备份。
    pub fn import_json_text(&mut self, text: &str) -> Result<BatchImportStats, String> {
        let stats = import_json(&mut self.workspace, text)?;
        if stats.replaced_workspace {
            self.undo = UndoStack::default();
            self.fresh_pdf_sources.clear();
        }
        self.dirty.mark_full();
        Ok(stats)
    }

    /// 递归导入目录并处理主键碰撞。
    pub fn import_folder_tree(&mut self, dir: &Path, now: i64) -> Result<BatchImportStats, String> {
        let mut scanned = scan_folder(dir, now)?;
        remap_colliding_folders(&self.workspace.folders, &mut scanned.folders, &mut scanned.papers);
        self.workspace.folders.extend(scanned.folders);
        let stats = add_papers_deduped(&mut self.workspace, scanned.papers);
        renormalize_full(&mut self.workspace, &mut self.dirty);
        Ok(stats)
    }

    /// 幂等导入本地 Zotero 库。
    pub fn import_zotero(&mut self, db_path: &Path, lib_id: &str, now: i64) -> Result<ZoteroImportStats, String> {
        let stats = import_zotero_sqlite(db_path, lib_id, &mut self.workspace, now)?;
        self.dirty.mark_full();
        Ok(stats)
    }

    /// 创建完整快照。
    pub fn create_backup(&self, backup_root: &Path, keep_limit: usize) -> Result<SnapshotManifest, String> {
        if self.has_unsaved_changes() { return Err("文献库有未保存的更改，请先保存".into()); }
        create_snapshot(self.db_ref().map_err(|e| e.to_string())?, backup_root, keep_limit)
    }

    /// 列出已有快照。
    pub fn list_backups(&self, backup_root: &Path) -> Result<Vec<SnapshotManifest>, String> {
        list_snapshots(backup_root)
    }

    /// 热恢复失败时保留当前工作区与历史。
    pub fn restore_backup(&mut self, backup_root: &Path, snapshot_id: &str) -> Result<(), String> {
        self.save_incremental().and_then(SaveReceipt::into_result).map_err(|e| e.to_string())?;
        self.db_ref().and_then(LibraryDb::checkpoint_wal).map_err(|e| e.to_string())?;
        self.db.take();
        if let Err(err) = restore_snapshot(backup_root, snapshot_id, &self.library_dir, &self.config_dir) {
            if self.library_dir.join("litboard.sqlite").is_file() {
                self.db = Some(LibraryDb::open(&self.library_dir).map_err(|e| format!("{err}，重开原库失败：{e}"))?);
            }
            return Err(err);
        }
        *self = Self::open(&self.config_dir, &self.library_dir).map_err(|e| e.to_string())?;
        Ok(())
    }
}
