//! 文件夹树排序、拖动嵌套、根级移动与删除持久化实现（对齐 Electron `folder-drag.js` 语义）。

#[path = "folder_import.rs"]
pub(crate) mod folder_import;

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{FolderSnapshot, normalize_workspace};
use litboard_ui::FolderDropMode;
use std::collections::BTreeSet;
#[path = "folder_move.rs"]
mod folder_move;
#[path = "folder_delete.rs"]
mod folder_delete;
#[path = "trash_ops.rs"]
pub(crate) mod trash;

impl AppState {
    /// 移动或重排文件夹（支持同级前插/后插、拖入嵌套、移回根级并严防循环嵌套）。
    pub(crate) fn handle_move_folder(
        &mut self,
        source_id: &str,
        target_id: Option<&str>,
        mode: FolderDropMode,
        fx: &mut DispatchEffects,
    ) {
        self.handle_move_folders(&[source_id.to_owned()], target_id, mode, fx);
    }

    /// 一次拖动按整树顺序放置源集合并统一保存。
    pub(crate) fn handle_move_folders(&mut self, source_ids: &[String], target_id: Option<&str>, mode: FolderDropMode, fx: &mut DispatchEffects) {
        let mut folders = self.workspace_ref().folders.clone();
        match folder_move::apply_move(&mut folders, source_ids, target_id, mode, now_millis()) {
            Ok(true) => {},
            Ok(false) => return,
            Err(reason) => { fx.toast = Some(reason.into()); return; }
        }
        if !self.persist_folders_mutation(folders, fx) { return; }
        if mode == FolderDropMode::Inside
            && let Some(tid) = target_id
        {
            self.view.expanded_folders.insert(tid.to_owned());
        }
        fx.toast = Some("已更新文件夹排序与层级".into());
    }

    /// 删除单目录兼容入口沿用子树事务。
    pub(crate) fn handle_delete_folder(&mut self, folder_id: &str, fx: &mut DispatchEffects) {
        self.delete_folder_subtrees(&BTreeSet::from([folder_id.to_owned()]), None, fx);
    }

    /// 记住选择器打开时的实际目标目录。
    pub(crate) fn request_folder_import(&mut self, target: Option<String>, fx: &mut DispatchEffects) {
        if self.pending_folder_import_target.is_some() { return; }
        let target = target.unwrap_or_default();
        if !self.is_folder_import_target(&target) {
            fx.toast = Some("导入目标文件夹已不存在".into());
            return;
        }
        self.pending_folder_import_target = Some(target);
        self.record_command("files:pick-folder", "{}");
        fx.file_dialog = Some(litboard_platform::DialogRequest::PickFolder);
    }

    /// 接收选择器结果并复核已有导入目标。
    pub fn complete_folder_import_dialog(&mut self, paths: Vec<std::path::PathBuf>) -> Result<(), String> {
        let Some(target) = self.pending_folder_import_target.take() else { return Ok(()); };
        if paths.is_empty() { return Ok(()); }
        if !self.is_folder_import_target(&target) { return Err("导入目标文件夹已不存在".into()); }
        if !target.is_empty() && let Some(service) = &self.library
            && !service.has_committed_folder(&target).map_err(|e| format!("无法确认导入目标：{e}"))?
        {
            return Err("导入目标文件夹已不存在".into());
        }
        self.start_folder_import(paths, (!target.is_empty()).then_some(target))
    }

    /// 根目录和存在的有效目录允许导入。
    fn is_folder_import_target(&self, target: &str) -> bool {
        target.is_empty() || self.workspace_ref().folders.iter().any(|folder| folder.id == target && folder.deleted_at.is_none())
    }

    /// 重命名有效目录，同级名称不区分大小写。
    pub(crate) fn handle_rename_folder(&mut self, folder_id: &str, name: &str, fx: &mut DispatchEffects) {
        let name: String = name.trim().chars().take(80).collect();
        let mut folders = self.workspace_ref().folders.clone();
        let Some(pos) = folders.iter().position(|f| f.id == folder_id && f.deleted_at.is_none()) else { return };
        if name.is_empty() || folder_name_exists(&folders, &folders[pos].parent_id, &name, Some(folder_id)) {
            fx.toast = Some("文件夹名称为空或该位置已存在同名文件夹".into());
            return;
        }
        if name == folders[pos].name { return; }
        folders[pos].name = name.clone();
        folders[pos].updated_at = now_millis();
        if !self.persist_folders_mutation(folders, fx) { return; }
        fx.toast = Some(format!("已重命名为「{name}」"));
    }

    /// 只保存变化的目录并检查提交结果。
    fn persist_folders_mutation(&mut self, folders: Vec<FolderSnapshot>, fx: &mut DispatchEffects) -> bool {
        if let Some(svc) = &mut self.library {
            let changed: Vec<_> = folders.into_iter().filter(|f| {
                svc.workspace().folders.iter().find(|old| old.id == f.id) != Some(f)
            }).collect();
            svc.begin_history_group();
            for f in changed { svc.upsert_folder(f); }
            svc.finish_history_group("folder_mutation");
            if !self.persist_action(fx) { return false; }
        } else {
            self.push_memory_undo();
            self.memory_ws.folders = folders;
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
        true
    }
}

/// 检测同一父目录中已存在的名称。
pub(crate) fn folder_name_exists(folders: &[FolderSnapshot], parent: &str, name: &str, exclude: Option<&str>) -> bool {
    let name = name.to_lowercase();
    folders.iter().any(|f| f.deleted_at.is_none() && f.parent_id == parent
        && exclude != Some(f.id.as_str()) && f.name.to_lowercase() == name)
}

/// 多选并集包含每个实际选中节点的所有活跃后代。
pub(crate) fn selected_folder_descendants(folders: &[FolderSnapshot], selected: &BTreeSet<String>) -> BTreeSet<String> {
    if selected.is_empty() { return BTreeSet::new(); }
    let mut children: std::collections::HashMap<&str, Vec<&str>> = std::collections::HashMap::new();
    for folder in folders.iter().filter(|f| f.deleted_at.is_none()) {
        children.entry(&folder.parent_id).or_default().push(&folder.id);
    }
    let mut pending: Vec<&str> = selected.iter().map(String::as_str).collect();
    let mut found = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if found.insert(id.to_owned()) && let Some(kids) = children.get(id) { pending.extend(kids); }
    }
    found
}
