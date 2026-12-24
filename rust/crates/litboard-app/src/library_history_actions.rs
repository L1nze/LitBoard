//! 文献库撤销重做与界面反馈。

use crate::state::{AppState, DispatchEffects};
#[path = "snapshot_history.rs"]
mod snapshot_history;

impl AppState {
    /// 回放历史并刷新文献和治理投影。
    pub(crate) fn handle_undo_redo(&mut self, is_undo: bool, fx: &mut DispatchEffects) {
        let before = self.snapshot_identities();
        if !before.is_empty() && let Some(service) = &self.library
            && let Err(error) = service.data_version().and_then(|v| service.verify_sync_base(v)) {
            fx.toast = Some(self.report_library_error("回放网页快照", error));
            return;
        }
        let changed = if self.library.is_some() {
            self.replay_library_history(is_undo, fx)
        } else {
            self.apply_memory_undo_redo(is_undo)
        };
        if !changed { return; }
        self.sync_snapshot_history(before, fx);
        self.rebuild_projection();
        if self.view.gov.dedupe_open {
            self.view.gov.dedupe_groups = crate::governance_scan::scan_dedupe_groups(self.workspace_ref());
        }
        if self.view.gov.author_merge_open {
            self.view.gov.author_groups = crate::governance_scan::scan_author_groups(self.workspace_ref());
        }
        fx.toast.get_or_insert_with(|| if is_undo { "已撤销上一步操作" } else { "已重做操作" }.into());
    }

    /// 路径历史已提交时保留无关待保存变更。
    fn replay_library_history(&mut self, is_undo: bool, fx: &mut DispatchEffects) -> bool {
        use litboard_library::HistoryReplay;
        let Some(service) = &mut self.library else { return false };
        match service.replay_history(is_undo) {
            Ok(HistoryReplay::Empty) => false,
            Ok(HistoryReplay::Pending) => self.persist_action(fx),
            Ok(HistoryReplay::Persisted(warning)) => {
                let (undo, redo) = service.history_flags();
                self.sync_undo_flags(undo, redo);
                fx.toast = warning;
                true
            }
            Err(error) => {
                fx.toast = Some(self.report_library_error("回放文件重命名", error));
                false
            }
        }
    }
}
