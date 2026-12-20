//! LitBoard 文献库工作区服务：整合 SQLite、资产备份、查询、导入、增量保存与撤销栈。

#![forbid(unsafe_code)]

mod dirty;

use dirty::{
    DirtyTracker, mark_workspace_diff, merge_receipt_signatures, normalize_upserted_paper,
    remap_colliding_folders, renormalize_full, sync_tag_colors_projection,
};
use litboard_assets::{
    SnapshotManifest, create_snapshot, list_snapshots, move_managed_dirs, rebase_workspace_paths,
    restore_snapshot,
};
use litboard_core::{UndoStack, WorkspaceSignatures};
use litboard_db::{DbError, LibraryDb, SaveReceipt};
use litboard_import::{
    BatchImportStats, ZoteroImportStats, add_papers_deduped, import_bibtex, import_json,
    import_ris, import_zotero_sqlite, scan_folder,
};
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    WorkspaceSnapshot, normalize_workspace, project_paper_notes,
};
use litboard_query::{QueryContext, matches_query, parse_query};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// 文献库高层工作区服务。
pub struct WorkspaceService {
    config_dir: PathBuf,
    library_dir: PathBuf,
    db: Option<LibraryDb>,
    workspace: WorkspaceSnapshot,
    base_signatures: WorkspaceSignatures,
    dirty: DirtyTracker,
    undo: UndoStack,
}

impl WorkspaceService {
    /// 打开隔离或正式配置/库目录并加载归一化工作区（同步预热底层签名缓存）。
    pub fn open(config_dir: &Path, library_dir: &Path) -> Result<Self, DbError> {
        let mut db = LibraryDb::open(library_dir)?;
        let (workspace, base_signatures) = db.load_state_with_signatures()?;
        Ok(Self {
            config_dir: config_dir.to_path_buf(),
            library_dir: library_dir.to_path_buf(),
            db: Some(db),
            workspace,
            base_signatures,
            dirty: DirtyTracker::default(),
            undo: UndoStack::default(),
        })
    }

    fn db_ref(&self) -> Result<&LibraryDb, DbError> {
        self.db.as_ref().ok_or_else(|| DbError::Io("database handle closed".into()))
    }

    fn db_mut(&mut self) -> Result<&mut LibraryDb, DbError> {
        self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))
    }

    /// 返回当前内存工作区快照只读视图。
    pub fn workspace(&self) -> &WorkspaceSnapshot { &self.workspace }

    /// 返回上次确认的基线签名表。
    pub fn base_signatures(&self) -> &WorkspaceSignatures { &self.base_signatures }

    /// 返回底层主库累计提交版本号（供外部收藏缓存失效联动）。
    pub fn commit_revision(&self) -> Result<u64, DbError> { Ok(self.db_ref()?.commit_revision()) }

    /// 返回底层主库 `PRAGMA data_version`。
    pub fn data_version(&self) -> Result<i64, DbError> { self.db_ref()?.data_version() }

    /// 按查询语法筛选当前未删除文献。
    pub fn search(&self, query: &str) -> Vec<&PaperSnapshot> {
        let ctx = QueryContext { folders: &self.workspace.folders, notes: &self.workspace.notes };
        let parsed = parse_query(query).ok();
        self.workspace.papers.iter().filter(|p| p.deleted_at.is_none()).filter(|p| match &parsed {
            Some(ast) => matches_query(ast, p, &ctx),
            None => p.title.to_lowercase().contains(&query.trim().to_lowercase()),
        }).collect()
    }

    /// 新增或更新文献（单实体归一化并入撤销栈）。
    pub fn upsert_paper(&mut self, paper: PaperSnapshot) {
        let before = self.workspace.clone();
        let idx = if let Some(pos) = self.workspace.papers.iter().position(|p| p.id == paper.id) {
            self.workspace.papers[pos] = paper;
            pos
        } else {
            self.workspace.papers.push(paper);
            self.workspace.papers.len() - 1
        };
        normalize_upserted_paper(&mut self.workspace, idx, &mut self.dirty);
        self.undo.push("upsert_paper", before, self.workspace.clone());
    }

    /// 软删除文献（置 `deleted_at` 墓碑，可撤销）。
    pub fn soft_delete_paper(&mut self, paper_id: &str, deleted_at: i64) -> bool {
        let before = self.workspace.clone();
        let Some(p) = self.workspace.papers.iter_mut().find(|p| p.id.as_str() == paper_id) else {
            return false;
        };
        p.deleted_at = Some(deleted_at);
        p.updated_at = deleted_at;
        self.dirty.papers.insert(paper_id.to_owned());
        self.undo.push("soft_delete_paper", before, self.workspace.clone());
        true
    }

    /// 永久硬删除文献（直接级联清库，按契约不入撤销栈）。
    pub fn permanent_delete_paper(&mut self, paper_id: &str) -> Result<(), DbError> {
        self.db_mut()?.delete_paper(paper_id)?;
        self.workspace.papers.retain(|p| p.id.as_str() != paper_id);
        self.workspace.notes.retain(|n| n.paper_id != paper_id);
        self.base_signatures.papers.remove(paper_id);
        self.base_signatures.notes.retain(|id, _| self.workspace.notes.iter().any(|n| n.id == *id));
        self.dirty.papers.remove(paper_id);
        Ok(())
    }

    /// 新增或更新目录。
    pub fn upsert_folder(&mut self, folder: FolderSnapshot) {
        let before = self.workspace.clone();
        if let Some(slot) = self.workspace.folders.iter_mut().find(|f| f.id == folder.id) {
            *slot = folder;
        } else {
            self.workspace.folders.push(folder);
        }
        renormalize_full(&mut self.workspace, &mut self.dirty);
        self.undo.push("upsert_folder", before, self.workspace.clone());
    }

    /// 新增或更新独立笔记（同步反投影关联文献 `paper.notes`）。
    pub fn upsert_note(&mut self, note: NoteSnapshot) {
        let before = self.workspace.clone();
        let (note_id, paper_id) = (note.id.clone(), note.paper_id.clone());
        if let Some(slot) = self.workspace.notes.iter_mut().find(|n| n.id == note.id) {
            *slot = note;
        } else {
            self.workspace.notes.push(note);
        }
        self.dirty.notes.insert(note_id);
        if !paper_id.is_empty()
            && let Some(pos) = self.workspace.papers.iter().position(|p| p.id.as_str() == paper_id)
        {
            project_paper_notes(&mut self.workspace.papers[pos..=pos], &self.workspace.notes);
            self.dirty.papers.insert(paper_id);
        }
        self.undo.push("upsert_note", before, self.workspace.clone());
    }

    /// 新增或更新智能检索。
    pub fn upsert_saved_search(&mut self, search: SavedSearchSnapshot) {
        let id = search.id.clone();
        if let Some(slot) = self.workspace.saved_searches.iter_mut().find(|s| s.id == search.id) {
            *slot = search;
        } else {
            self.workspace.saved_searches.push(search);
        }
        self.dirty.saved_searches.insert(id);
    }

    /// 设置标签颜色记录。
    pub fn set_tag_color(&mut self, record: TagColorRecordSnapshot) {
        let tag = record.tag.clone();
        if let Some(slot) = self.workspace.tag_color_records.iter_mut().find(|r| r.tag == record.tag) {
            *slot = record;
        } else {
            self.workspace.tag_color_records.push(record);
        }
        sync_tag_colors_projection(&mut self.workspace);
        self.dirty.tag_colors.insert(tag);
    }

    /// 增量提交本地修改到 SQLite（脏实体走 O(|delta|) 快路径，并逐实体推进无冲突基线）。
    pub fn save_incremental(&mut self) -> Result<SaveReceipt, DbError> {
        if self.dirty.is_clean() {
            return Ok(SaveReceipt::default());
        }
        let is_full = self.dirty.full_dirty;
        let rcpt = if is_full {
            let ws = self.workspace.clone();
            let base = self.base_signatures.clone();
            self.db_mut()?.save_state(ws, Some(&base))?
        } else {
            let delta = self.dirty.build_delta(&self.workspace);
            let base = &self.base_signatures;
            self.db.as_mut().ok_or_else(|| DbError::Io("database handle closed".into()))?
                .save_delta(&delta, Some(base))?
        };
        merge_receipt_signatures(&mut self.base_signatures, &rcpt, is_full);
        self.dirty.clear_committed(&rcpt);
        Ok(rcpt)
    }

    /// 整库替换写入（用于显式整库恢复或大库批量灌入）。
    pub fn replace_all(&mut self, next: WorkspaceSnapshot) -> Result<(), DbError> {
        let sigs = self.db_mut()?.replace_state(next.clone())?;
        self.workspace = normalize_workspace(next);
        self.base_signatures = sigs;
        self.dirty.clear_all();
        Ok(())
    }

    /// 撤销最近一次会话级编辑。
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.undo() else { return false };
        mark_workspace_diff(&self.workspace, &prev, &mut self.dirty);
        self.workspace = prev;
        true
    }

    /// 重做最近撤销的编辑。
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.undo.redo() else { return false };
        mark_workspace_diff(&self.workspace, &next, &mut self.dirty);
        self.workspace = next;
        true
    }

    /// 保存附件阅读位置（`readpos:<paper>:<att>`）。
    pub fn set_read_position(&self, key: &str, pos: &Value) -> Result<(), DbError> {
        self.db_ref()?.set_setting(key, pos)
    }

    /// 读取阅读位置设置。
    pub fn get_read_position(&self, key: &str) -> Result<Option<Value>, DbError> {
        self.db_ref()?.get_setting(key)
    }

    /// 导入 BibTeX 文本。
    pub fn import_bibtex_text(&mut self, text: &str) -> BatchImportStats {
        self.dirty.mark_full();
        import_bibtex(&mut self.workspace, text)
    }

    /// 导入 RIS 文本。
    pub fn import_ris_text(&mut self, text: &str) -> BatchImportStats {
        self.dirty.mark_full();
        import_ris(&mut self.workspace, text)
    }

    /// 导入 CSL-JSON 或整库备份 JSON。
    pub fn import_json_text(&mut self, text: &str) -> Result<BatchImportStats, String> {
        let stats = import_json(&mut self.workspace, text)?;
        self.dirty.mark_full();
        Ok(stats)
    }

    /// 整棵目录一次去重导入并合并新建目录（自动避开既有目录 ID 碰撞）。
    pub fn import_folder_tree(&mut self, dir: &Path, now: i64) -> Result<BatchImportStats, String> {
        let mut scanned = scan_folder(dir, now)?;
        remap_colliding_folders(&self.workspace.folders, &mut scanned.folders, &mut scanned.papers);
        self.workspace.folders.extend(scanned.folders);
        let stats = add_papers_deduped(&mut self.workspace, scanned.papers);
        renormalize_full(&mut self.workspace, &mut self.dirty);
        Ok(stats)
    }

    /// 幂等导入 Zotero 本地库。
    pub fn import_zotero(&mut self, db_path: &Path, lib_id: &str, now: i64) -> Result<ZoteroImportStats, String> {
        let stats = import_zotero_sqlite(db_path, lib_id, &mut self.workspace, now)?;
        self.dirty.mark_full();
        Ok(stats)
    }

    /// 创建完整快照。
    pub fn create_backup(&self, backup_root: &Path, keep_limit: usize) -> Result<SnapshotManifest, String> {
        create_snapshot(self.db_ref().map_err(|e| e.to_string())?, backup_root, keep_limit)
    }

    /// 列出已有快照。
    pub fn list_backups(&self, backup_root: &Path) -> Result<Vec<SnapshotManifest>, String> {
        list_snapshots(backup_root)
    }

    /// 先关闭主库句柄释放文件锁，再校验并恢复快照，最后重新打开加载工作区。
    pub fn restore_backup(&mut self, backup_root: &Path, snapshot_id: &str) -> Result<(), String> {
        if let Some(db) = self.db.take() {
            let _ = db.checkpoint_wal();
            drop(db);
        }
        if let Err(err) = restore_snapshot(backup_root, snapshot_id, &self.library_dir, &self.config_dir) {
            if let Ok(mut fallback) = LibraryDb::open(&self.library_dir)
                && let Ok((ws, sigs)) = fallback.load_state_with_signatures()
            {
                self.workspace = ws;
                self.base_signatures = sigs;
                self.db = Some(fallback);
            }
            return Err(err);
        }
        let mut reopened = LibraryDb::open(&self.library_dir).map_err(|e| e.to_string())?;
        let (ws, sigs) = reopened.load_state_with_signatures().map_err(|e| e.to_string())?;
        self.workspace = ws;
        self.base_signatures = sigs;
        self.dirty.clear_all();
        self.db = Some(reopened);
        Ok(())
    }

    /// 按搬移语义迁移受管配置目录并重写工作区路径后提交落盘。
    pub fn move_config_dir(&mut self, next_config_dir: &Path) -> Result<usize, String> {
        move_managed_dirs(&self.config_dir, next_config_dir)?;
        let rebased = rebase_workspace_paths(&mut self.workspace, &self.config_dir, next_config_dir);
        self.config_dir = next_config_dir.to_path_buf();
        if rebased > 0 {
            self.dirty.mark_full();
            self.save_incremental().map_err(|e| e.to_string())?;
        }
        Ok(rebased)
    }
}
