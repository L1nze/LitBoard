//! 目录子树删除的目标确认与一次性提交。

use super::selected_folder_descendants;
use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_ui::governance_types::FolderDeleteReview;
use std::collections::BTreeSet;

impl AppState {
    /// 预览目录根及全部受影响子目录。
    pub(crate) fn request_folder_deletion(&mut self, roots: &[String]) {
        let folders = &self.workspace_ref().folders;
        let root_ids: BTreeSet<_> = folders.iter()
            .filter(|f| f.deleted_at.is_none() && roots.contains(&f.id))
            .map(|f| f.id.clone()).collect();
        if root_ids.is_empty() { return; }
        let names = folders.iter().filter(|f| root_ids.contains(&f.id))
            .map(|f| f.name.clone()).collect();
        let target_ids = selected_folder_descendants(folders, &root_ids);
        self.view.gov.folder_delete = Some(FolderDeleteReview { root_ids, target_ids, names });
    }

    /// 核对确认后的目录子树并一次保存。
    pub(crate) fn delete_folder_subtrees(&mut self, roots: &BTreeSet<String>, confirmed: Option<&BTreeSet<String>>, fx: &mut DispatchEffects) {
        let folders = &self.workspace_ref().folders;
        let active: BTreeSet<_> = folders.iter().filter(|f| f.deleted_at.is_none() && roots.contains(&f.id))
            .map(|f| f.id.clone()).collect();
        let targets = selected_folder_descendants(folders, &active);
        if confirmed.is_some_and(|expected| *expected != targets) {
            fx.toast = Some("文件夹已变化，请重新确认删除范围".into());
            return;
        }
        if targets.is_empty() { return; }
        if let Some(service) = &mut self.library {
            if let Err(error) = service.tombstone_folders(&targets, now_millis()) {
                fx.toast = Some(self.report_library_error("删除文件夹", error));
                return;
            }
        } else {
            self.delete_memory_folders(&targets);
        }
        if let Some(service) = &self.library {
            let (undo, redo) = service.history_flags();
            self.sync_undo_flags(undo, redo);
        }
        self.view.expanded_folders.retain(|id| !targets.contains(id));
        self.rebuild_projection();
        fx.toast = Some(format!("已删除 {} 个文件夹（文献已保留）", targets.len()));
    }

    /// 合成工作区模拟一次事务及一次撤销。
    fn delete_memory_folders(&mut self, targets: &BTreeSet<String>) {
        self.push_memory_undo();
        let now = now_millis();
        for folder in self.memory_ws.folders.iter_mut().filter(|f| targets.contains(&f.id)) {
            folder.deleted_at = Some(now);
            folder.updated_at = now;
        }
        for paper in &mut self.memory_ws.papers {
            paper.folder_ids.retain(|id| !targets.contains(id));
        }
        self.mark_memory_dirty();
    }
}
