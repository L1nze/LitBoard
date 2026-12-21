//! 实体补丁只记录实际变化的行，包括派生字段与联动笔记。

use super::*;
use litboard_model::normalize_folders;

type Rows<T> = Vec<(String, Option<T>)>;

#[derive(Default)]
pub(super) struct Patch {
    papers: Rows<PaperSnapshot>,
    notes: Rows<NoteSnapshot>,
    folders: Rows<FolderSnapshot>,
    searches: Rows<SavedSearchSnapshot>,
    colors: Rows<TagColorRecordSnapshot>,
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
        let ws = &service.workspace;
        let next = Patch {
            papers: capture(&self.papers, &ws.papers, |r| r.id.as_str()),
            notes: capture(&self.notes, &ws.notes, |r| &r.id),
            folders: capture(&self.folders, &ws.folders, |r| &r.id),
            searches: capture(&self.searches, &ws.saved_searches, |r| &r.id),
            colors: capture(&self.colors, &ws.tag_color_records, |r| &r.tag),
        };
        service.undo.push(label, self, next);
    }

    /// 还原变动行并刷新颜色投影。
    fn apply(&self, ws: &mut WorkspaceSnapshot, dirty: &mut DirtyTracker) {
        apply(&self.papers, &mut ws.papers, |r| r.id.as_str(), &mut dirty.papers);
        apply(&self.notes, &mut ws.notes, |r| &r.id, &mut dirty.notes);
        apply(&self.folders, &mut ws.folders, |r| &r.id, &mut dirty.folders);
        apply(&self.searches, &mut ws.saved_searches, |r| &r.id, &mut dirty.saved_searches);
        apply(&self.colors, &mut ws.tag_color_records, |r| &r.tag, &mut dirty.tag_colors);
        if !self.colors.is_empty() { sync_tag_colors_projection(ws); }
    }
}

impl WorkspaceService {
    /// 新增或编辑文献并捕获引用键与笔记联动。
    pub fn upsert_paper(&mut self, paper: PaperSnapshot) {
        let ws = &mut self.workspace;
        let mut patch = Patch::default();
        let id = paper.id.as_str().to_owned();
        let (idx, prev) = put(&mut ws.papers, paper, |p| p.id.as_str());
        patch.papers.push((id, prev));
        let notes = ws.notes.len();
        normalize_upserted_paper(ws, idx, &mut self.dirty, &mut patch.papers);
        patch.notes.extend(ws.notes[notes..].iter().map(|n| (n.id.clone(), None)));
        patch.record("upsert_paper", self);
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
    pub fn undo(&mut self) -> bool { self.apply_history(true) }

    /// 重做上一步操作。
    pub fn redo(&mut self) -> bool { self.apply_history(false) }

    /// 根据补丁局部恢复变更。
    fn apply_history(&mut self, undo: bool) -> bool {
        let Some(patch) = self.undo.step(undo) else { return false };
        patch.apply(&mut self.workspace, &mut self.dirty);
        true
    }
}
