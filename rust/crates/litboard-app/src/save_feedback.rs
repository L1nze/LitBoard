//! 展示持久化错误并保持退出守卫与撤销状态同步。

use crate::state::{AppState, DispatchEffects};
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;

impl AppState {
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
        if self.upsert_paper_and_persist(paper) { return true; }
        fx.toast = self.view.status_banner.clone();
        false
    }
}
