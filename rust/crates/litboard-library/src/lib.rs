//! LitBoard 文献库工作区服务：整合 SQLite、资产备份、查询、导入、增量保存与撤销栈。

#![forbid(unsafe_code)]

use litboard_assets::{
    SnapshotManifest, create_snapshot, list_snapshots, move_managed_dirs, rebase_workspace_paths,
    restore_snapshot,
};
use litboard_core::{UndoStack, WorkspaceSignatures, workspace_signatures};
use litboard_db::{DbError, LibraryDb, SaveReceipt};
use litboard_import::{
    BatchImportStats, ZoteroImportStats, add_papers_deduped, import_bibtex, import_json,
    import_ris, import_zotero_sqlite, scan_folder,
};
use litboard_model::{
    FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot,
    WorkspaceSnapshot, normalize_workspace,
};
use litboard_query::{QueryContext, matches_query, parse_query};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 文献库高层工作区服务。
pub struct WorkspaceService {
    config_dir: PathBuf,
    library_dir: PathBuf,
    db: Option<LibraryDb>,
    workspace: WorkspaceSnapshot,
    base_signatures: WorkspaceSignatures,
    undo: UndoStack,
}

impl WorkspaceService {
    /// 打开隔离或正式配置/库目录并加载归一化工作区。
    pub fn open(config_dir: &Path, library_dir: &Path) -> Result<Self, DbError> {
        let db = LibraryDb::open(library_dir)?;
        let workspace = db.load_state()?;
        let base_signatures = workspace_signatures(&workspace);
        Ok(Self {
            config_dir: config_dir.to_path_buf(),
            library_dir: library_dir.to_path_buf(),
            db: Some(db),
            workspace,
            base_signatures,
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
    pub fn workspace(&self) -> &WorkspaceSnapshot {
        &self.workspace
    }

    /// 返回上次确认的基线签名表。
    pub fn base_signatures(&self) -> &WorkspaceSignatures {
        &self.base_signatures
    }

    /// 按查询语法筛选当前未删除文献。
    pub fn search(&self, query: &str) -> Vec<&PaperSnapshot> {
        let ctx = QueryContext { folders: &self.workspace.folders, notes: &self.workspace.notes };
        let parsed = parse_query(query).ok();
        self.workspace
            .papers
            .iter()
            .filter(|p| p.deleted_at.is_none())
            .filter(|p| match &parsed {
                Some(ast) => matches_query(ast, p, &ctx),
                None => p.title.to_lowercase().contains(&query.trim().to_lowercase()),
            })
            .collect()
    }

    /// 新增或更新文献（自动入撤销栈）。
    pub fn upsert_paper(&mut self, paper: PaperSnapshot) {
        let before = self.workspace.clone();
        if let Some(slot) = self.workspace.papers.iter_mut().find(|p| p.id == paper.id) {
            *slot = paper;
        } else {
            self.workspace.papers.push(paper);
        }
        self.workspace = normalize_workspace(self.workspace.clone());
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
        self.undo.push("soft_delete_paper", before, self.workspace.clone());
        true
    }

    /// 永久硬删除文献（直接级联清库，按契约不入撤销栈）。
    pub fn permanent_delete_paper(&mut self, paper_id: &str) -> Result<(), DbError> {
        self.db_mut()?.delete_paper(paper_id)?;
        self.workspace.papers.retain(|p| p.id.as_str() != paper_id);
        self.workspace.notes.retain(|n| n.paper_id != paper_id);
        self.base_signatures = workspace_signatures(&self.workspace);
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
        self.workspace = normalize_workspace(self.workspace.clone());
        self.undo.push("upsert_folder", before, self.workspace.clone());
    }

    /// 新增或更新独立笔记。
    pub fn upsert_note(&mut self, note: NoteSnapshot) {
        let before = self.workspace.clone();
        if let Some(slot) = self.workspace.notes.iter_mut().find(|n| n.id == note.id) {
            *slot = note;
        } else {
            self.workspace.notes.push(note);
        }
        self.workspace = normalize_workspace(self.workspace.clone());
        self.undo.push("upsert_note", before, self.workspace.clone());
    }

    /// 新增或更新智能检索。
    pub fn upsert_saved_search(&mut self, search: SavedSearchSnapshot) {
        if let Some(slot) = self.workspace.saved_searches.iter_mut().find(|s| s.id == search.id) {
            *slot = search;
        } else {
            self.workspace.saved_searches.push(search);
        }
    }

    /// 设置标签颜色记录。
    pub fn set_tag_color(&mut self, record: TagColorRecordSnapshot) {
        if let Some(slot) = self.workspace.tag_color_records.iter_mut().find(|r| r.tag == record.tag) {
            *slot = record;
        } else {
            self.workspace.tag_color_records.push(record);
        }
        self.workspace = normalize_workspace(self.workspace.clone());
    }

    /// 增量提交本地修改到 SQLite 并推进无冲突实体的确认基线。
    pub fn save_incremental(&mut self) -> Result<SaveReceipt, DbError> {
        let ws = self.workspace.clone();
        let base = self.base_signatures.clone();
        let rcpt = self.db_mut()?.save_state(ws, Some(&base))?;
        if rcpt.conflicts.is_empty() {
            self.base_signatures = rcpt.signatures.clone();
        }
        Ok(rcpt)
    }

    /// 整库替换写入（用于显式整库恢复或大库批量灌入）。
    pub fn replace_all(&mut self, next: WorkspaceSnapshot) -> Result<(), DbError> {
        let sigs = self.db_mut()?.replace_state(next.clone())?;
        self.workspace = normalize_workspace(next);
        self.base_signatures = sigs;
        Ok(())
    }

    /// 撤销最近一次会话级编辑。
    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo.undo() { self.workspace = prev; true } else { false }
    }

    /// 重做最近撤销的编辑。
    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.undo.redo() { self.workspace = next; true } else { false }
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
        import_bibtex(&mut self.workspace, text)
    }

    /// 导入 RIS 文本。
    pub fn import_ris_text(&mut self, text: &str) -> BatchImportStats {
        import_ris(&mut self.workspace, text)
    }

    /// 导入 CSL-JSON 或整库备份 JSON。
    pub fn import_json_text(&mut self, text: &str) -> Result<BatchImportStats, String> {
        import_json(&mut self.workspace, text)
    }

    /// 整棵目录一次去重导入并合并新建目录（自动避开既有目录 ID 碰撞）。
    pub fn import_folder_tree(&mut self, dir: &Path, now: i64) -> Result<BatchImportStats, String> {
        let mut scanned = scan_folder(dir, now)?;
        remap_colliding_folders(&self.workspace.folders, &mut scanned.folders, &mut scanned.papers);
        self.workspace.folders.extend(scanned.folders);
        let stats = add_papers_deduped(&mut self.workspace, scanned.papers);
        self.workspace = normalize_workspace(self.workspace.clone());
        Ok(stats)
    }

    /// 幂等导入 Zotero 本地库。
    pub fn import_zotero(&mut self, db_path: &Path, lib_id: &str, now: i64) -> Result<ZoteroImportStats, String> {
        import_zotero_sqlite(db_path, lib_id, &mut self.workspace, now)
    }

    /// 创建完整快照。
    pub fn create_backup(&self, backup_root: &Path, keep_limit: usize) -> Result<SnapshotManifest, String> {
        let db = self.db_ref().map_err(|e| e.to_string())?;
        create_snapshot(db, backup_root, keep_limit)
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
        let restore_res = restore_snapshot(backup_root, snapshot_id, &self.library_dir, &self.config_dir);
        let reopened = LibraryDb::open(&self.library_dir).map_err(|e| e.to_string())?;
        self.workspace = reopened.load_state().map_err(|e| e.to_string())?;
        self.base_signatures = workspace_signatures(&self.workspace);
        self.db = Some(reopened);
        restore_res.map(|_| ())
    }

    /// 按搬移语义迁移受管配置目录并重写工作区路径后提交落盘。
    pub fn move_config_dir(&mut self, next_config_dir: &Path) -> Result<usize, String> {
        move_managed_dirs(&self.config_dir, next_config_dir)?;
        let rebased = rebase_workspace_paths(&mut self.workspace, &self.config_dir, next_config_dir);
        self.config_dir = next_config_dir.to_path_buf();
        self.save_incremental().map_err(|e| e.to_string())?;
        Ok(rebased)
    }
}

/// 若新扫描的目录 ID 与工作区已有目录碰撞，重映射目录与文献上的目录引用。
fn remap_colliding_folders(
    existing: &[FolderSnapshot],
    folders: &mut [FolderSnapshot],
    papers: &mut [PaperSnapshot],
) {
    let mut used: HashSet<String> = existing.iter().map(|f| f.id.clone()).collect();
    let mut remap: HashMap<String, String> = HashMap::new();
    for f in folders.iter_mut() {
        if !used.insert(f.id.clone()) {
            let base = f.id.clone();
            let mut seq = 2usize;
            while !used.insert(format!("{base}_{seq}")) {
                seq += 1;
            }
            let next = format!("{base}_{seq}");
            remap.insert(base, next.clone());
            f.id = next;
        }
    }
    if remap.is_empty() {
        return;
    }
    for f in folders.iter_mut() {
        if let Some(mapped) = remap.get(&f.parent_id) {
            f.parent_id = mapped.clone();
        }
    }
    for p in papers.iter_mut() {
        for fid in &mut p.folder_ids {
            if let Some(mapped) = remap.get(fid) {
                *fid = mapped.clone();
            }
        }
    }
}
