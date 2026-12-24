//! 实体补丁只记录实际变化的行，包括派生字段与联动笔记。

use super::*;
use litboard_model::normalize_folders;

#[path = "history_group.rs"]
mod history_group;
#[path = "history_tombstones.rs"]
mod tombstones;
#[path = "pdf_path_history.rs"]
mod pdf_paths;
pub use pdf_paths::PdfPathMove;

/// 撤销或重做的落盘状态。
#[derive(Debug, PartialEq, Eq)]
pub enum HistoryReplay {
    /// 没有可回放的历史。
    Empty,
    /// 工作区已变化，等待常规增量保存。
    Pending,
    /// 文件和文献路径已经一起落盘。
    Persisted(Option<String>),
}

type Rows<T> = Vec<(String, Option<T>)>;

#[derive(Default)]
pub(super) struct Patch {
    papers: Rows<PaperSnapshot>,
    notes: Rows<NoteSnapshot>,
    folders: Rows<FolderSnapshot>,
    searches: Rows<SavedSearchSnapshot>,
    colors: Rows<TagColorRecordSnapshot>,
    pdf_moves: Vec<PdfPathMove>,
}

/// 根据变动主键提取同一批实体的当前版本。
fn capture<T: Clone>(rows: &Rows<T>, src: &[T], key: fn(&T) -> &str) -> Rows<T> {
    rows.iter().map(|(id, _)| (id.clone(), src.iter().find(|r| key(r) == id).cloned())).collect()
}

/// 应用补丁并保留待删除实体的主键。
fn apply<T: Clone>(rows: &Rows<T>, dst: &mut Vec<T>, key: fn(&T) -> &str, dirty: &mut std::collections::HashSet<String>) {
    for (id, value) in rows {
        dirty.insert(id.clone());
        match (dst.iter().position(|r| key(r) == id), value) {
            (Some(i), Some(r)) => dst[i] = r.clone(),
            (None, Some(r)) => dst.push(r.clone()),
            (Some(i), None) => { dst.remove(i); }
            (None, None) => {}
        }
    }
}

/// 替换一行或追加新行并返回旧值。
fn put<T>(rows: &mut Vec<T>, value: T, key: fn(&T) -> &str) -> (usize, Option<T>) {
    if let Some(i) = rows.iter().position(|r| key(r) == key(&value)) {
        return (i, Some(std::mem::replace(&mut rows[i], value)));
    }
    rows.push(value);
    (rows.len() - 1, None)
}

impl Patch {
    /// 仅捕获受影响实体用于重做。
    fn record(self, label: &str, service: &mut WorkspaceService) {
        service.fresh_pdf_sources.retain(|id| !self.touches_paper(id));
        if let Some(group) = &mut service.history_group {
            group.append(self);
            return;
        }
        let ws = &service.workspace;
        let next = Patch {
            papers: capture(&self.papers, &ws.papers, |r| r.id.as_str()),
            notes: capture(&self.notes, &ws.notes, |r| &r.id),
            folders: capture(&self.folders, &ws.folders, |r| &r.id),
            searches: capture(&self.searches, &ws.saved_searches, |r| &r.id),
            colors: capture(&self.colors, &ws.tag_color_records, |r| &r.tag),
            pdf_moves: self.pdf_moves.iter().map(PdfPathMove::reverse).collect(),
        };
        service.undo.push(label, self, next);
    }

    /// 判断历史补丁是否涉及指定题录、关联或所属笔记。
    fn touches_paper(&self, id: &str) -> bool {
        self.papers.iter().any(|(pid, paper)| pid == id || paper.as_ref().is_some_and(|p| {
            p.related_ids.iter().any(|related| related == id)
        })) || self.notes.iter().any(|(_, note)| note.as_ref().is_some_and(|n| n.paper_id == id))
    }

    /// 判断撤销补丁是否修改指定文献。
    fn changes_paper(&self, id: &str) -> bool {
        self.papers.iter().any(|(pid, _)| pid == id)
    }

    /// 判断补丁是否新增指定文献。
    fn creates_paper(&self, id: &str) -> bool {
        self.papers.iter().any(|(pid, paper)| pid == id && paper.is_none())
    }

    /// 核对补丁中的完整文献快照。
    fn matches_paper(&self, paper: &PaperSnapshot) -> bool {
        self.papers.iter().any(|(id, snapshot)| id == paper.id.as_str() && snapshot.as_ref() == Some(paper))
    }

    /// 还原变动行并刷新颜色投影。
    fn apply(&self, ws: &mut WorkspaceSnapshot, dirty: &mut DirtyTracker) {
        let mut papers = self.papers.clone();
        for (id, snapshot) in &mut papers {
            if let Some(previous) = snapshot
                && let Some(current) = ws.papers.iter().find(|p| p.id.as_str() == id) {
                previous.last_read_at = previous.last_read_at.max(current.last_read_at);
            }
        }
        apply(&papers, &mut ws.papers, |r| r.id.as_str(), &mut dirty.papers);
        apply(&self.notes, &mut ws.notes, |r| &r.id, &mut dirty.notes);
        apply(&self.folders, &mut ws.folders, |r| &r.id, &mut dirty.folders);
        apply(&self.searches, &mut ws.saved_searches, |r| &r.id, &mut dirty.saved_searches);
        apply(&self.colors, &mut ws.tag_color_records, |r| &r.tag, &mut dirty.tag_colors);
        if !self.colors.is_empty() { sync_tag_colors_projection(ws); }
    }
}

impl WorkspaceService {
    /// 确认来源创建补丁仍在本会话历史内且内容未改。
    pub fn is_fresh_pdf_source(&self, paper: &PaperSnapshot) -> bool {
        let id = paper.id.as_str();
        self.fresh_pdf_sources.contains(id) && fresh_creation_matches(&self.undo, paper)
    }

    /// 去掉已编辑或已离开有界历史的自动归并候选。
    pub(super) fn prune_fresh_pdf_sources(&mut self) {
        let workspace = &self.workspace;
        let history = &self.undo;
        self.fresh_pdf_sources.retain(|id| workspace.papers.iter().find(|p| p.id.as_str() == id)
            .is_some_and(|paper| fresh_creation_matches(history, paper)));
    }

    /// 移除会复活来源或覆盖目标的旧补丁，保留无关历史。
    pub(super) fn finish_fresh_pdf_history(&mut self, source: &str, target: &str) {
        self.undo.retain(|entry| !entry.before.touches_paper(source) && !entry.after.touches_paper(source)
            && !entry.before.changes_paper(target) && !entry.after.changes_paper(target));
        self.fresh_pdf_sources.remove(source);
        self.prune_fresh_pdf_sources();
    }

    /// 仅在已确认的基线和数据版本仍有效时原子替换文献库。
    pub fn replace_all_if_unchanged(&mut self, next: WorkspaceSnapshot, version: i64) -> Result<(), DbError> {
        if self.has_unsaved_changes() {
            return Err(DbError::Io("文献库有未保存的更改，请先保存".into()));
        }
        let base = self.base_signatures.clone();
        let sigs = self.db_mut()?.replace_state_checked(next.clone(), &base, version, |path, fingerprint| {
            litboard_assets::sha256_file(path).is_ok_and(|(hash, _)| hash == fingerprint)
        })?;
        let next = normalize_workspace(next);
        self.changes.capture_replacement(&self.base_signatures, &sigs, &self.workspace.papers, &next.papers);
        self.workspace = next;
        self.base_signatures = sigs;
        self.dirty.clear_all();
        self.undo = UndoStack::default();
        self.fresh_pdf_sources.clear();
        Ok(())
    }

    /// 新增或编辑文献并捕获引用键与笔记联动。
    pub fn upsert_paper(&mut self, paper: PaperSnapshot) {
        let ws = &mut self.workspace;
        let mut patch = Patch::default();
        let id = paper.id.as_str().to_owned();
        let (idx, prev) = put(&mut ws.papers, paper, |p| p.id.as_str());
        let fresh = prev.is_none() && id.starts_with("p_imp_");
        patch.papers.push((id.clone(), prev));
        let notes = ws.notes.len();
        normalize_upserted_paper(ws, idx, &mut self.dirty, &mut patch.papers);
        patch.notes.extend(ws.notes[notes..].iter().map(|n| (n.id.clone(), None)));
        patch.record("upsert_paper", self);
        if fresh {
            self.fresh_pdf_sources.insert(id);
            self.fresh_pdf_sources.retain(|id| self.undo.entries().any(|entry| entry.before.creates_paper(id)));
        }
    }

    /// 软删除文献并保留原始版本。
    pub fn soft_delete_paper(&mut self, paper_id: &str, deleted_at: i64) -> bool {
        let Some(p) = self.workspace.papers.iter_mut().find(|p| p.id.as_str() == paper_id) else { return false };
        let mut patch = Patch::default();
        patch.papers.push((paper_id.to_owned(), Some(p.clone())));
        p.deleted_at = Some(deleted_at);
        p.updated_at = deleted_at;
        self.dirty.papers.insert(paper_id.to_owned());
        patch.record("soft_delete_paper", self);
        true
    }

    /// 更新目录并记录破环及目录归属变动。
    pub fn upsert_folder(&mut self, folder: FolderSnapshot) {
        let ws = &mut self.workspace;
        let mut patch = Patch::default();
        let mut next = ws.folders.clone();
        let id = folder.id.clone();
        put(&mut next, folder, |r| &r.id);
        normalize_folders(&mut next);
        let Some(current) = next.iter().find(|f| f.id == id) else { return };
        if current.deleted_at.is_some() {
            for p in ws.papers.iter_mut().filter(|p| p.folder_ids.contains(&id)) {
                patch.papers.push((p.id.as_str().into(), Some(p.clone())));
                self.dirty.papers.insert(p.id.as_str().into());
                p.folder_ids.retain(|k| k != &id);
            }
        }
        for f in &next {
            let prev = ws.folders.iter().find(|r| r.id == f.id);
            if prev != Some(f) {
                patch.folders.push((f.id.clone(), prev.cloned()));
                self.dirty.folders.insert(f.id.clone());
            }
        }
        ws.folders = next;
        patch.record("upsert_folder", self);
    }

    /// 写入笔记并同步新旧文献的笔记投影。
    pub fn upsert_note(&mut self, note: NoteSnapshot) {
        let ws = &mut self.workspace;
        let mut patch = Patch::default();
        let id = note.id.clone();
        let (idx, prev) = put(&mut ws.notes, note, |r| &r.id);
        let old = prev.as_ref().map_or("", |n| n.paper_id.as_str());
        let new = &ws.notes[idx].paper_id;
        for p in ws.papers.iter_mut().filter(|p| p.id.as_str() == old || p.id.as_str() == new) {
            patch.papers.push((p.id.as_str().into(), Some(p.clone())));
            project_paper_notes(std::slice::from_mut(p), &ws.notes);
            self.dirty.papers.insert(p.id.as_str().into());
        }
        self.dirty.notes.insert(id.clone());
        patch.notes.push((id, prev));
        patch.record("upsert_note", self);
    }

    /// 更新智能检索并记录旧值。
    pub fn upsert_saved_search(&mut self, search: SavedSearchSnapshot) {
        if search.name.trim().is_empty() || search.query.trim().is_empty() { return; }
        let mut patch = Patch::default();
        let id = search.id.clone();
        let (_, prev) = put(&mut self.workspace.saved_searches, search, |r| &r.id);
        self.dirty.saved_searches.insert(id.clone());
        patch.searches.push((id, prev));
        patch.record("upsert_saved_search", self);
    }

    /// 更新标签色并记录旧值。
    pub fn set_tag_color(&mut self, record: TagColorRecordSnapshot) {
        let mut patch = Patch::default();
        let tag = record.tag.clone();
        let (_, prev) = put(&mut self.workspace.tag_color_records, record, |r| &r.tag);
        sync_tag_colors_projection(&mut self.workspace);
        self.dirty.tag_colors.insert(tag.clone());
        patch.colors.push((tag, prev));
        patch.record("set_tag_color", self);
    }

    /// 返回撤销与重做可用状态。
    pub fn history_flags(&self) -> (bool, bool) { (self.undo.can_undo(), self.undo.can_redo()) }

    /// 撤销上一步操作。
    pub fn undo(&mut self) -> bool { self.replay_history(true).is_ok_and(|step| step != HistoryReplay::Empty) }

    /// 重做上一步操作。
    pub fn redo(&mut self) -> bool { self.replay_history(false).is_ok_and(|step| step != HistoryReplay::Empty) }

    /// 回放文献补丁或同时回放 PDF 路径和文件名。
    pub fn replay_history(&mut self, undo: bool) -> Result<HistoryReplay, DbError> {
        let Some(patch) = self.undo.step(undo) else { return Ok(HistoryReplay::Empty) };
        if !patch.pdf_moves.is_empty() {
            let moves = patch.pdf_moves.clone();
            let expected = patch.papers.clone();
            return match self.replay_pdf_paths(&moves, &expected) {
                Ok(warning) => Ok(HistoryReplay::Persisted(warning)),
                Err(error) => { self.undo.step(!undo); Err(error) }
            };
        }
        self.fresh_pdf_sources.retain(|id| !patch.touches_paper(id));
        patch.apply(&mut self.workspace, &mut self.dirty);
        Ok(HistoryReplay::Pending)
    }
}

/// 核实来源条目对应的唯一初始创建记录。
fn fresh_creation_matches(history: &UndoStack<Patch>, paper: &PaperSnapshot) -> bool {
    let id = paper.id.as_str();
    let mut related = history.entries().filter(|entry| entry.before.touches_paper(id) || entry.after.touches_paper(id));
    related.next().is_some_and(|entry| entry.before.creates_paper(id) && entry.after.matches_paper(paper))
        && related.next().is_none()
}
