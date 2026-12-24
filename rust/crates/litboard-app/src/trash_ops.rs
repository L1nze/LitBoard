//! 回收站保留期、永久墓碑及旧版标记接收。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{NoteSnapshot, PaperSnapshot, project_paper_notes};
use litboard_types::PaperId;
use litboard_ui::{GovAction, PaperBatchChange};
use std::collections::BTreeSet;

const RETENTION_MS: i64 = 30 * 86_400_000;
const HIDDEN_MARK: &str = "litboard.trashHiddenAt";

/// 在保留期内且当前删除版本未永久隐藏。
pub(crate) fn in_trash(paper: &PaperSnapshot, now: i64) -> bool {
    paper.deleted_at.is_some_and(|deleted| {
        deleted >= now.saturating_sub(RETENTION_MS) && !permanently_hidden(paper)
    })
}

/// 隐藏标记仅匹配当前删除事件。
fn permanently_hidden(paper: &PaperSnapshot) -> bool {
    paper.deleted_at.is_some_and(|deleted| {
        paper.source_meta.get(HIDDEN_MARK).and_then(serde_json::Value::as_i64) == Some(deleted)
    })
}

/// 在题录元数据中持久化当前删除标记。
fn mark_hidden(paper: &mut PaperSnapshot, deleted: i64) {
    paper.source_meta.insert(HIDDEN_MARK.into(), deleted.into());
}

impl AppState {
    /// 接收同库已验证的旧隐藏标记，返回新标记数。
    pub fn import_legacy_trash_marks(&mut self, ids: &[PaperId]) -> Result<usize, String> {
        let ids: BTreeSet<_> = ids.iter().collect();
        let marked: Vec<_> = self.workspace_ref().papers.iter()
            .filter(|p| ids.contains(&p.id) && !permanently_hidden(p))
            .filter_map(|p| {
                let mut p = p.clone();
                let deleted = p.deleted_at?;
                mark_hidden(&mut p, deleted);
                Some(p)
            }).collect();
        let count = marked.len();
        if count > 0 { self.commit_tombstones(marked, Vec::new(), false)?; }
        Ok(count)
    }

    /// 剔除恢复或重新删除后的旧隐藏标记。
    pub(crate) fn prune_trash_marks(&mut self) {
        let discarded = self.workspace_ref().papers.iter()
            .filter(|p| p.source_meta.contains_key(HIDDEN_MARK) && !permanently_hidden(p))
            .map(|p| {
                let mut p = p.clone();
                p.source_meta.remove(HIDDEN_MARK);
                p
            }).collect::<Vec<_>>();
        if !discarded.is_empty() && let Err(error) = self.commit_tombstones(discarded, Vec::new(), false) {
            self.report_library_error("清理失效回收站标记", error);
        }
    }

    /// 以全部可恢复文献打开对应确认入口。
    pub(crate) fn request_trash_scope(&mut self, permanent: bool, fx: &mut DispatchEffects) {
        let now = now_millis();
        let ids: Vec<_> = self.workspace_ref().papers.iter().filter(|p| in_trash(p, now))
            .map(|p| p.id.clone()).collect();
        if ids.is_empty() { fx.toast = Some("回收站已经是空的".into()); return; }
        let action = if permanent { GovAction::RequestDeletePapers { ids, permanent } }
            else { GovAction::ReviewPaperChange { ids, change: PaperBatchChange::Restore } };
        self.dispatch_governance(action, fx);
    }

    /// 永久标记仍可恢复的文献及独立附属笔记。
    pub(crate) fn purge_trash_targets(&mut self, ids: &[PaperId], fx: &mut DispatchEffects) {
        let now = now_millis();
        let ids: BTreeSet<_> = ids.iter().collect();
        let ws = self.workspace_ref();
        let targets: BTreeSet<_> = ws.papers.iter().filter(|p| ids.contains(&p.id) && in_trash(p, now))
            .map(|p| p.id.to_string()).collect();
        if targets.is_empty() {
            fx.toast = Some("只能永久删除回收站中的文献".into());
            return;
        }
        let (papers, notes) = mark_tombstones(&ws.papers, &ws.notes, &targets, now);
        if let Err(error) = self.commit_tombstones(papers, notes, true) {
            fx.toast = Some(self.report_library_error("永久删除", error));
            return;
        }
        self.view.gov.checked_ids.retain(|id| !targets.contains(id.as_str()));
        fx.toast = Some(format!("已彻底删除 {} 篇文献", targets.len()));
    }

    /// 持久化墓碑，不移除数据库行或文件。
    fn commit_tombstones(&mut self, papers: Vec<PaperSnapshot>, notes: Vec<NoteSnapshot>, irreversible: bool) -> Result<(), String> {
        if let Some(service) = &mut self.library {
            service.save_trash_marks(papers, notes, irreversible).map_err(|e| e.to_string())?;
        } else {
            for paper in papers {
                if let Some(row) = self.memory_ws.papers.iter_mut().find(|row| row.id == paper.id) { *row = paper; }
            }
            for note in notes {
                if let Some(row) = self.memory_ws.notes.iter_mut().find(|row| row.id == note.id) { *row = note; }
            }
            if irreversible {
                self.memory_undo.clear();
                self.memory_redo.clear();
                self.mark_memory_dirty();
            }
        }
        if irreversible { self.sync_undo_flags(false, false); }
        self.rebuild_projection();
        Ok(())
    }
}

/// 生成与旧版一致的题录、笔记及互链变动。
fn mark_tombstones(papers: &[PaperSnapshot], notes: &[NoteSnapshot], targets: &BTreeSet<String>, now: i64) -> (Vec<PaperSnapshot>, Vec<NoteSnapshot>) {
    let notes = notes.iter().filter(|note| note.deleted_at.is_none() && targets.contains(&note.paper_id)).cloned()
        .map(|mut note| { note.deleted_at = Some(now); note.updated_at = now; note }).collect();
    let papers = papers.iter().filter_map(|p| {
        let target = targets.contains(p.id.as_str());
        if !target && !p.related_ids.iter().any(|id| targets.contains(id)) { return None; }
        let mut paper = p.clone();
        paper.related_ids.retain(|id| !targets.contains(id));
        paper.updated_at = now;
        if target {
            paper.deleted_at = Some(now);
            mark_hidden(&mut paper, now);
            project_paper_notes(std::slice::from_mut(&mut paper), &[]);
        }
        Some(paper)
    }).collect();
    (papers, notes)
}
