//! 展示持久化错误并保持退出守卫与撤销状态同步。

use crate::state::{AppState, DispatchEffects};
use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, normalize_workspace};

impl AppState {
    /// 保存文献并向调用者报告提交状态。
    pub(crate) fn upsert_paper_and_persist(&mut self, paper: PaperSnapshot) -> bool {
        self.persist_paper(paper).is_ok()
    }

    /// 保存文献并返回实际提交错误，失败时保留工作区草稿。
    pub(crate) fn persist_paper(&mut self, paper: PaperSnapshot) -> Result<(), String> {
        if let Some(svc) = &mut self.library {
            svc.upsert_paper(paper);
            let result = self.retry_library_save();
            self.rebuild_projection();
            return result;
        } else {
            self.push_memory_undo();
            if let Some(slot) = self.memory_ws.papers.iter_mut().find(|p| p.id == paper.id) {
                *slot = paper;
            } else {
                self.memory_ws.papers.push(paper);
            }
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
        Ok(())
    }

    /// 返回真实库中尚未保存的本地更改。
    pub fn has_unsaved_library_changes(&self) -> bool {
        self.library.as_ref().is_some_and(WorkspaceService::has_unsaved_changes)
    }

    /// 手动重试增量保存并检查回执冲突。
    pub fn retry_library_save(&mut self) -> Result<(), String> {
        let Some(svc) = self.library.as_mut() else { return Ok(()) };
        let (undo, redo) = svc.history_flags();
        let result = svc.save_incremental().and_then(|r| r.into_result());
        self.sync_undo_flags(undo, redo);
        if let Err(e) = result {
            self.mark_memory_dirty();
            return Err(self.report_library_error("保存", e));
        }
        if self.view.dirty {
            self.lifecycle.dirty = false;
            self.view.dirty = false;
            self.view.status_banner = None;
            self.view.sync_status = "本地更改已保存".into();
        }
        Ok(())
    }

    /// 状态栏与提示条共用同一条错误信息。
    pub(crate) fn report_library_error(&mut self, operation: &str, err: impl ToString) -> String {
        let reason = err.to_string();
        let message = if reason.contains("LITBOARD_CONFLICT") {
            format!("{operation}冲突，其他窗口已修改记录，未覆盖对方更改。{reason}")
        } else { format!("{operation}失败：{reason}") };
        let text = if self.has_unsaved_library_changes() {
            self.mark_memory_dirty();
            format!("{message}。未保存的更改已保留，请勿关闭窗口。")
        } else { message };
        self.view.status_banner = Some(text.clone());
        self.view.sync_status = text.clone();
        text
    }

    /// 提交批量操作并阻止后续误报成功。
    pub(crate) fn persist_action(&mut self, fx: &mut DispatchEffects) -> bool {
        if let Err(err) = self.retry_library_save() {
            fx.toast = Some(err);
            self.rebuild_projection();
            return false;
        }
        true
    }

    /// 文献提交失败时保留草稿和错误提示。
    pub(crate) fn persist_paper_action(&mut self, paper: PaperSnapshot, fx: &mut DispatchEffects) -> bool {
        if let Err(err) = self.persist_paper(paper) {
            fx.toast = Some(err);
            return false;
        }
        true
    }

    /// 判断是否存在阻断重载的任务。
    fn reload_library_blocked(&self) -> bool {
        self.settings_rt.bg.sync_revision.is_some()
            || self.settings_rt.bg.webdav_read_busy
            || self.view.integrations.folder_import_running
            || self.integrations.folder_import.is_some()
            || self.pending_json_restore.is_some()
            || self.view.sync_dialogs.remote_plan_open
    }

    /// 检查重载会放弃的未保存内容。
    fn has_reload_edits(&self) -> bool {
        self.has_unsaved_library_changes()
            || self.has_note_drafts()
            || self.has_paper_form_edits()
            || !self.view.new_note_title.trim().is_empty()
            || self.view.reader_workbench.comment_draft_changed()
    }

    /// 重载后清空表单与笔记草稿。
    fn clear_reload_drafts(&mut self) {
        self.view.cancel_inline_edit();
        self.clear_inline_note_edit();
        let wb = &mut self.view.reader_workbench;
        wb.detail_notes_failed = false;
        wb.detail_notes_draft.clone_from(&wb.detail_notes_base);
        wb.note_draft_failed = false;
        wb.note_draft_content.clone_from(&wb.note_draft_base);
        wb.note_input_at = None;
        wb.clear_comment_draft();
        self.view.new_note_title.clear();
        self.view.new_note_content.clear();
        self.view.new_note_paper_id = None;
        self.view.new_note_pending_id = None;
        for note in self.view.workspace_notes.values_mut() {
            note.title.clone_from(&note.base.title);
            note.content.clone_from(&note.base.content);
            note.problem = None;
        }
    }

    /// 有未保存内容时等待确认，执行前复查任务。
    pub(crate) fn handle_reload_library(&mut self, confirmed: bool, fx: &mut DispatchEffects) {
        if self.library.is_none() || confirmed != self.view.reload_confirm_open { return; }
        self.view.reload_confirm_open = false;
        if self.reload_library_blocked() {
            fx.toast = Some("当前有同步、导入或恢复任务进行中，请稍后再重新加载".into());
            return;
        }
        if !confirmed && self.has_reload_edits() {
            self.view.reload_confirm_open = true;
            return;
        }
        self.reload_library_from_disk(fx);
    }

    /// 读取成功后才清理草稿和冲突。
    fn reload_library_from_disk(&mut self, fx: &mut DispatchEffects) {
        let Some(svc) = &mut self.library else { return };
        if let Err(err) = svc.reload_from_disk() {
            let previous = self.view.status_banner.take();
            fx.toast = Some(self.report_library_error("重新加载", err));
            if previous.is_some() { self.view.status_banner = previous; }
            return;
        }
        self.view.dirty = false;
        self.lifecycle.dirty = false;
        self.view.status_banner = None;
        self.view.sync_status = "本地 WAL 就绪".into();
        self.clear_reload_drafts();
        self.acknowledge_sync_edits();
        self.sync_undo_flags(false, false);
        self.rebuild_projection();
        fx.toast = Some("已从数据库重新加载最新记录".into());
    }
}

#[cfg(test)]
#[path = "storage_hardening_tests.rs"]
mod hardening_tests;
