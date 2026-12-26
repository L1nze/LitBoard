//! 工作区脏实体追踪、单实体快路径归一化与目录 ID 碰撞重映射辅助。

use litboard_core::WorkspaceSignatures;
use litboard_db::{SaveReceipt, WorkspaceDelta};
use litboard_model::{
    FolderSnapshot, PaperSnapshot, WorkspaceSnapshot, assign_citation_keys,
    migrate_legacy_paper_notes, normalize_paper, normalize_workspace, project_paper_notes,
};
use std::collections::{BTreeMap, HashMap, HashSet};

/// 追踪自上次落盘以来的脏实体集合，支撑大库 O(|delta|) 增量保存。
#[derive(Debug, Default, Clone)]
pub(crate) struct DirtyTracker {
    pub full_dirty: bool,
    pub papers: HashSet<String>,
    pub notes: HashSet<String>,
    pub folders: HashSet<String>,
    pub saved_searches: HashSet<String>,
    pub tag_colors: HashSet<String>,
}

impl DirtyTracker {
    /// 标记需要走全量归一化对比保存（用于撤销/重做/批量导入/目录变更）。
    pub fn mark_full(&mut self) {
        self.full_dirty = true;
    }

    /// 清空全部脏标记。
    pub fn clear_all(&mut self) {
        self.full_dirty = false;
        self.papers.clear();
        self.notes.clear();
        self.folders.clear();
        self.saved_searches.clear();
        self.tag_colors.clear();
    }

    /// 判断当前是否没有任何待提交变更。
    pub fn is_clean(&self) -> bool {
        !self.full_dirty
            && self.papers.is_empty()
            && self.notes.is_empty()
            && self.folders.is_empty()
            && self.saved_searches.is_empty()
            && self.tag_colors.is_empty()
    }

    /// 提取变更实体与明确移除的主键。
    pub fn build_delta(&self, ws: &WorkspaceSnapshot) -> WorkspaceDelta {
        let mut delta = WorkspaceDelta {
            removed: Vec::new(),
            papers: ws.papers.iter().filter(|p| self.papers.contains(p.id.as_str())).cloned().collect(),
            notes: ws.notes.iter().filter(|n| self.notes.contains(&n.id)).cloned().collect(),
            folders: ws.folders.iter().filter(|f| self.folders.contains(&f.id)).cloned().collect(),
            saved_searches: ws
                .saved_searches
                .iter()
                .filter(|s| self.saved_searches.contains(&s.id) && !s.name.trim().is_empty() && !s.query.trim().is_empty())
                .cloned()
                .collect(),
            tag_color_records: ws.tag_color_records.iter().filter(|r| self.tag_colors.contains(&r.tag)).cloned().collect(),
        };
        delta.removed.extend(missing("papers", &self.papers, delta.papers.iter().map(|p| p.id.as_str())));
        delta.removed.extend(missing("notes", &self.notes, delta.notes.iter().map(|n| n.id.as_str())));
        delta.removed.extend(missing("folders", &self.folders, delta.folders.iter().map(|f| f.id.as_str())));
        delta.removed.extend(missing("savedSearches", &self.saved_searches, delta.saved_searches.iter().map(|s| s.id.as_str())));
        delta.removed.extend(missing("tagColorRecords", &self.tag_colors, delta.tag_color_records.iter().map(|r| r.tag.as_str())));
        delta
    }

    /// 保留所有未成功提交的冲突标记并重置全量脏标志。
    pub fn clear_committed(&mut self, rcpt: &SaveReceipt) {
        self.clear_all();
        for conflict in &rcpt.conflicts {
            match conflict.collection {
                "papers" => { self.papers.insert(conflict.id.clone()); }
                "notes" => { self.notes.insert(conflict.id.clone()); }
                "folders" => { self.folders.insert(conflict.id.clone()); }
                "savedSearches" => { self.saved_searches.insert(conflict.id.clone()); }
                "tagColorRecords" => { self.tag_colors.insert(conflict.id.clone()); }
                _ => { self.full_dirty = true; }
            }
        }
    }
}

/// 从脏主键中筛出撤销后消失的行。
fn missing<'a>(name: &'static str, ids: &HashSet<String>, live: impl Iterator<Item = &'a str>) -> Vec<litboard_db::RemovedId> {
    let present: HashSet<_> = live.collect();
    ids.iter().filter(|id| !present.contains(id.as_str())).map(|id| (name, id.clone())).collect()
}

/// 合并已提交签名并移除删除记录。
pub(crate) fn merge_receipt_signatures(base: &mut WorkspaceSignatures, rcpt: &SaveReceipt) {
    litboard_db::forget(base, &rcpt.removed);
    let next = &rcpt.signatures;
    let conflicted: HashSet<(&str, &str)> = rcpt.conflicts.iter().map(|c| (c.collection, c.id.as_str())).collect();
    merge_map(&mut base.papers, &next.papers, "papers", &conflicted);
    merge_map(&mut base.notes, &next.notes, "notes", &conflicted);
    merge_map(&mut base.folders, &next.folders, "folders", &conflicted);
    merge_map(&mut base.saved_searches, &next.saved_searches, "savedSearches", &conflicted);
    merge_map(&mut base.tag_color_records, &next.tag_color_records, "tagColorRecords", &conflicted);
}

/// 合并单个集合的无冲突签名。
fn merge_map(
    dst: &mut BTreeMap<String, String>,
    src: &BTreeMap<String, String>,
    collection: &str,
    conflicted: &HashSet<(&str, &str)>,
) {
    for (k, v) in src {
        if !conflicted.contains(&(collection, k.as_str())) {
            dst.insert(k.clone(), v.clone());
        }
    }
}

/// 归一化单篇文献并记录联动变更。
pub(crate) fn normalize_upserted_paper(ws: &mut WorkspaceSnapshot, idx: usize, dirty: &mut DirtyTracker,
    undo: &mut Vec<(String, Option<PaperSnapshot>)>) {
    let active_folders: HashSet<_> = ws.folders.iter().filter(|f| f.deleted_at.is_none()).map(|f| &f.id).collect();
    let paper = &mut ws.papers[idx];
    let pid = paper.id.as_str().to_owned();
    let has_legacy_notes = !paper.notes.trim().is_empty();
    normalize_paper(paper);
    paper.folder_ids.retain(|fid| active_folders.contains(fid));
    paper.related_ids.retain(|rid| !rid.trim().is_empty() && rid != pid.as_str());
    let key_lc = paper.key.trim().to_ascii_lowercase();
    if key_lc.is_empty() || ws.papers.iter().enumerate().any(|(i, p)| i != idx && p.key.eq_ignore_ascii_case(&key_lc)) {
        reassign_keys(ws, idx, dirty, undo);
    }
    if has_legacy_notes {
        let prev_notes = ws.notes.len();
        migrate_legacy_paper_notes(&mut ws.papers[idx..=idx], &mut ws.notes);
        for added in &ws.notes[prev_notes..] {
            dirty.notes.insert(added.id.clone());
        }
    }
    project_paper_notes(&mut ws.papers[idx..=idx], &ws.notes);
    dirty.papers.insert(pid);
}

/// 更新单条标签颜色后的轻量 `tag_colors` 投影同步。
pub(crate) fn sync_tag_colors_projection(ws: &mut WorkspaceSnapshot) {
    let mut map = BTreeMap::new();
    for rec in &mut ws.tag_color_records {
        rec.color = rec.color.trim().to_ascii_lowercase();
        if rec.deleted_at.is_none() && !rec.color.is_empty() {
            map.insert(rec.tag.clone(), rec.color.clone());
        }
    }
    ws.tag_colors = map;
}

/// 若新扫描的目录 ID 与工作区已有目录碰撞，重映射目录与文献上的目录引用。
pub(crate) fn remap_colliding_folders(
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

/// 就地移交所有权，避免复制整库。
pub(crate) fn renormalize_full(ws: &mut WorkspaceSnapshot, dirty: &mut DirtyTracker) {
    let empty = WorkspaceSnapshot {
        papers: Vec::new(), folders: Vec::new(), notes: Vec::new(), saved_searches: Vec::new(),
        tag_colors: BTreeMap::new(), tag_color_records: Vec::new(),
    };
    *ws = normalize_workspace(std::mem::replace(ws, empty));
    dirty.mark_full();
}

/// 仅在引用键碰撞时保存其他受影响文献。
fn reassign_keys(ws: &mut WorkspaceSnapshot, idx: usize, dirty: &mut DirtyTracker,
    undo: &mut Vec<(String, Option<PaperSnapshot>)>) {
    let old: Vec<_> = ws.papers.iter().map(|p| p.key.clone()).collect();
    assign_citation_keys(&mut ws.papers);
    for (i, (p, key)) in ws.papers.iter().zip(old).enumerate() {
        if i != idx && p.key != key {
            dirty.papers.insert(p.id.as_str().into());
            undo.push((p.id.as_str().into(), Some(PaperSnapshot { key, ..p.clone() })));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DirtyTracker;
    use litboard_db::{SaveConflict, SaveReceipt};

    /// 验证部分冲突时重置 full_dirty 并保留各集合冲突 ID。
    #[test]
    fn clear_committed_resets_full_dirty_and_keeps_conflicted_ids() {
        let mut dirty = DirtyTracker::default();
        dirty.mark_full();
        dirty.papers.insert("p_saved".into());
        dirty.folders.insert("f_saved".into());
        let rcpt = SaveReceipt {
            conflicts: vec![
                SaveConflict { collection: "papers", id: "p_conflict".into() },
                SaveConflict { collection: "notes", id: "n_conflict".into() },
                SaveConflict { collection: "folders", id: "f_conflict".into() },
                SaveConflict { collection: "savedSearches", id: "s_conflict".into() },
                SaveConflict { collection: "tagColorRecords", id: "t_conflict".into() },
            ],
            ..Default::default()
        };
        dirty.clear_committed(&rcpt);
        assert!(!dirty.full_dirty);
        assert_eq!(dirty.papers.iter().map(String::as_str).collect::<Vec<_>>(), vec!["p_conflict"]);
        assert_eq!(dirty.notes.iter().map(String::as_str).collect::<Vec<_>>(), vec!["n_conflict"]);
        assert_eq!(dirty.folders.iter().map(String::as_str).collect::<Vec<_>>(), vec!["f_conflict"]);
        assert_eq!(dirty.saved_searches.iter().map(String::as_str).collect::<Vec<_>>(), vec!["s_conflict"]);
        assert_eq!(dirty.tag_colors.iter().map(String::as_str).collect::<Vec<_>>(), vec!["t_conflict"]);
    }
}
