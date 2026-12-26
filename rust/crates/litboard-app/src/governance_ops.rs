//! 文献库治理动作分发、多选批量操作、通知中心与批量 SQLite 落盘辅助实现。

use crate::actions_library::now_millis;
#[path = "governance_bulk_fields.rs"]
mod bulk_fields;
#[path = "governance_bulk_papers.rs"]
mod bulk_papers;
pub(crate) use bulk_fields::apply_fields;
#[path = "governance_dispatch.rs"]
mod dispatch;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::export_papers_text;
use litboard_model::{
    NoteSnapshot, PaperSnapshot, TagColorRecordSnapshot, normalize_paper, normalize_workspace,
};
use litboard_types::PaperId;
use litboard_ui::{BulkEditDraft, ExportFormat, IssueItemView};

const MAX_ISSUES: usize = 20;

impl AppState {
    /// 记录错误或警告到通知中心（最多保留最近 20 条，最新在前）。
    pub fn push_issue(&mut self, level: &str, message: impl Into<String>) {
        let id = self.next_seq();
        let secs = (now_millis() / 1000) % 86_400;
        let time_label = format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60);
        self.view.gov.issues.insert(
            0,
            IssueItemView { id, level: level.to_owned(), message: message.into(), time_label },
        );
        self.view.gov.issues.truncate(MAX_ISSUES);
    }

    /// 切换单篇文献的批量勾选状态。
    fn toggle_check_paper(&mut self, id: PaperId) {
        self.view.folder_has_focus = false;
        self.view.paper_selection_anchor = Some(id.clone());
        if !self.view.gov.checked_ids.remove(&id) {
            self.view.gov.checked_ids.insert(id);
        }
    }

    /// 批量向已选文献追加单个标签并持久化。
    fn handle_bulk_add_tag(&mut self, tag: &str, fx: &mut DispatchEffects) {
        let clean = tag.trim();
        if clean.is_empty() {
            return;
        }
        let ids: Vec<PaperId> = self.view.gov.checked_ids.iter().cloned().collect();
        let now = now_millis();
        let mut modified = 0usize;
        for pid in ids {
            let Some(mut p) = self.find_paper_clone(&pid) else { continue };
            if !p.tags.iter().any(|t| t == clean) {
                p.tags.push(clean.to_owned());
                p.updated_at = now;
                normalize_paper(&mut p);
                self.upsert_paper_quiet(p);
                modified += 1;
            }
        }
        if !self.commit_governance(fx) { return; }
        fx.toast = Some(format!("已为 {modified} 篇文献添加标签「{clean}」"));
    }

    /// 批量归档兼容动作使用当前勾选范围。
    fn handle_bulk_add_folder(&mut self, folder_id: &str, fx: &mut DispatchEffects) {
        let ids: Vec<_> = self.view.gov.checked_ids.iter().cloned().collect();
        self.apply_folder_batch(&ids, folder_id, true, fx);
    }

    /// 将旧批量编辑入口接入统一字段变更。
    fn handle_apply_bulk_edit(&mut self, draft: BulkEditDraft, fx: &mut DispatchEffects) {
        let ids: Vec<_> = self.view.gov.checked_ids.iter().cloned().collect();
        if ids.is_empty() {
            self.push_issue("warn", "批量编辑未执行：尚未勾选文献");
            return;
        }
        self.apply_field_edits(&ids, &bulk_fields::legacy_fields(draft), fx);
    }

    /// 批量导出已勾选文献为 BibTeX / RIS / CSV 等格式并复制到剪贴板。
    fn handle_bulk_export(&mut self, fmt: ExportFormat, fx: &mut DispatchEffects) {
        let selected: Vec<PaperSnapshot> = self
            .workspace_ref().papers.iter()
            .filter(|p| self.view.gov.checked_ids.contains(&p.id))
            .cloned()
            .collect();
        if selected.is_empty() {
            self.push_issue("warn", "批量导出未命中已勾选文献");
            return;
        }
        let text = export_papers_text(&selected, fmt);
        self.view.export_format = fmt;
        self.view.export_preview = text.chars().take(1200).collect();
        self.copy_text_effect("library:bulk-export", text, fx);
    }

    /// 将当前单篇或勾选范围交给删除确认。
    fn request_paper_delete(&mut self, paper_id: Option<PaperId>, permanent: bool) {
        let ids = paper_id.map_or_else(|| self.view.gov.checked_ids.iter().cloned().collect(), |id| vec![id]);
        self.request_delete_targets(&ids, permanent);
    }

    /// 确认前只冻结有效目标。
    fn request_delete_targets(&mut self, ids: &[PaperId], permanent: bool) {
        let targets: Vec<_> = self.batch_papers(ids, permanent).map(|p| p.id.clone()).collect();
        if !targets.is_empty() { self.view.gov.paper_delete = Some((permanent, targets)); }
    }

    /// 按确认时冻结的目标删除文献。
    fn confirm_delete_targets(&mut self, ids: &[PaperId], permanent: bool, fx: &mut DispatchEffects) {
        if permanent {
            self.purge_targets(ids, fx);
        } else {
            self.soft_delete_targets(ids, fx);
        }
    }

    /// 沿用当前勾选集合执行兼容删除动作。
    fn handle_bulk_soft_delete(&mut self, fx: &mut DispatchEffects) {
        let ids: Vec<_> = self.view.gov.checked_ids.iter().cloned().collect();
        self.soft_delete_targets(&ids, fx);
    }

    /// 一次提交全部有效的软删除目标。
    fn soft_delete_targets(&mut self, ids: &[PaperId], fx: &mut DispatchEffects) {
        let ids: Vec<_> = self.batch_papers(ids, false).map(|p| p.id.clone()).collect();
        let now = now_millis();
        let count = if let Some(svc) = &mut self.library {
            let id_strs: Vec<&str> = ids.iter().map(PaperId::as_str).collect();
            match svc.soft_delete_papers_committed(&id_strs, now) {
                Ok(count) => {
                    let (undo, redo) = svc.history_flags();
                    self.sync_undo_flags(undo, redo);
                    self.rebuild_projection();
                    count
                }
                Err(err) => {
                    let msg = self.report_library_error("移入回收站", err);
                    fx.toast = Some(msg);
                    self.rebuild_projection();
                    return;
                }
            }
        } else {
            self.soft_delete_memory_targets(&ids, now, fx)
        };
        self.view.gov.checked_ids.retain(|id| !ids.contains(id));
        fx.toast = Some(format!("已批量移入回收站：{count} 篇"));
    }

    /// 内存模式下按单次历史组批量软删除。
    fn soft_delete_memory_targets(&mut self, ids: &[PaperId], now: i64, fx: &mut DispatchEffects) -> usize {
        let mut count = 0;
        self.with_history_group("library_delete", |app| {
            count = ids.iter().filter(|pid| app.soft_delete_quiet(pid, now)).count();
            app.commit_governance(fx);
        });
        count
    }

    /// 沿用当前勾选集合执行兼容恢复动作。
    fn handle_bulk_restore(&mut self, fx: &mut DispatchEffects) {
        let ids: Vec<_> = self.view.gov.checked_ids.iter().cloned().collect();
        self.restore_batch(&ids, fx);
    }

    /// 沿用当前勾选集合执行兼容清除动作。
    fn handle_bulk_purge(&mut self, fx: &mut DispatchEffects) {
        let ids: Vec<_> = self.view.gov.checked_ids.iter().cloned().collect();
        self.purge_targets(&ids, fx);
    }

    /// 永久删除沿用冻结范围及墓碑事务。
    fn purge_targets(&mut self, ids: &[PaperId], fx: &mut DispatchEffects) {
        self.purge_trash_targets(ids, fx);
    }

    /// 克隆指定 ID 的文献快照。
    pub(crate) fn find_paper_clone(&self, pid: &PaperId) -> Option<PaperSnapshot> {
        self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned()
    }

    /// 静默写入单篇文献（不立即重建投影，由批尾统一 `flush_and_rebuild`）。
    pub(crate) fn upsert_paper_quiet(&mut self, paper: PaperSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.upsert_paper(paper);
            self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo();
            if let Some(slot) = self.memory_ws.papers.iter_mut().find(|p| p.id == paper.id) {
                *slot = paper;
            } else {
                self.memory_ws.papers.push(paper);
            }
            self.mark_memory_dirty();
        }
    }

    /// 静默写入单条独立笔记。
    pub(crate) fn upsert_note_quiet(&mut self, note: NoteSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.upsert_note(note);
        } else if let Some(slot) = self.memory_ws.notes.iter_mut().find(|n| n.id == note.id) {
            *slot = note;
        } else {
            self.memory_ws.notes.push(note);
        }
    }

    /// 静默软删除单篇文献。
    pub(crate) fn soft_delete_quiet(&mut self, pid: &PaperId, now: i64) -> bool {
        if let Some(svc) = &mut self.library {
            let ok = svc.soft_delete_paper(pid.as_str(), now);
            if ok { self.sync_undo_flags(true, false); }
            ok
        } else if self.memory_ws.papers.iter().any(|p| &p.id == pid) {
            self.push_memory_undo();
            if let Some(p) = self.memory_ws.papers.iter_mut().find(|p| &p.id == pid) {
                p.deleted_at = Some(now);
                p.updated_at = now;
            }
            self.mark_memory_dirty();
            true
        } else {
            false
        }
    }

    /// 静默写入标签颜色记录。
    pub(crate) fn set_tag_color_quiet(&mut self, record: TagColorRecordSnapshot) {
        if let Some(svc) = &mut self.library {
            svc.set_tag_color(record);
        } else {
            if let Some(slot) = self.memory_ws.tag_color_records.iter_mut().find(|r| r.tag == record.tag) {
                *slot = record;
            } else {
                self.memory_ws.tag_color_records.push(record);
            }
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
    }

    /// 提交治理操作，冲突时保留待保存状态并阻止成功提示。
    pub(crate) fn commit_governance(&mut self, fx: &mut DispatchEffects) -> bool {
        if self.library.is_none() {
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
        }
        if !self.persist_action(fx) { return false; }
        self.rebuild_projection();
        true
    }

    /// 统一刷盘至 SQLite 并重建 UI 投影。
    pub(crate) fn flush_and_rebuild(&mut self) {
        if let Some(svc) = &mut self.library {
            if let Err(err) = svc.save_incremental() {
                self.push_issue("error", format!("SQLite 持久化失败：{err}"));
            }
        } else {
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
        }
        self.rebuild_projection();
    }
}
