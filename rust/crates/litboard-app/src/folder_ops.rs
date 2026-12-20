//! 文件夹树排序、拖动嵌套、根级移动与删除持久化实现（对齐 Electron `folder-drag.js` 语义）。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{FolderSnapshot, normalize_workspace};
use litboard_ui::FolderDropMode;

impl AppState {
    /// 移动或重排文件夹（支持同级前插/后插、拖入嵌套、移回根级并严防循环嵌套）。
    pub(crate) fn handle_move_folder(
        &mut self,
        source_id: &str,
        target_id: Option<&str>,
        mode: FolderDropMode,
        fx: &mut DispatchEffects,
    ) {
        let mut folders = self.workspace_ref().folders.clone();
        if !folders.iter().any(|f| f.id == source_id && f.deleted_at.is_none()) {
            return;
        }
        if let Some(tid) = target_id
            && (tid == source_id || is_descendant(&folders, source_id, tid))
        {
            fx.toast = Some("不能将文件夹移入自身或子文件夹中".into());
            return;
        }
        let Some((new_parent, insert_before)) = resolve_drop_target(&folders, source_id, target_id, mode) else {
            return;
        };
        reorder_siblings(&mut folders, source_id, &new_parent, insert_before.as_deref(), now_millis());
        self.persist_folders_mutation(folders);
        if mode == FolderDropMode::Inside
            && let Some(tid) = target_id
        {
            self.view.expanded_folders.insert(tid.to_owned());
        }
        fx.toast = Some("已更新文件夹排序与层级".into());
    }

    /// 软删除指定文件夹（文献保留不删，并清除该目录在文献上的失效引用）。
    pub(crate) fn handle_delete_folder(&mut self, folder_id: &str, fx: &mut DispatchEffects) {
        let now = now_millis();
        let mut folders = self.workspace_ref().folders.clone();
        let mut found = false;
        for f in &mut folders {
            if f.id == folder_id && f.deleted_at.is_none() {
                f.deleted_at = Some(now);
                f.updated_at = now;
                found = true;
            } else if f.parent_id == folder_id && f.deleted_at.is_none() {
                f.parent_id.clear();
                f.updated_at = now;
            }
        }
        if !found {
            return;
        }
        if self.view.selected_folder.as_deref() == Some(folder_id) {
            self.view.selected_folder = None;
        }
        self.persist_folders_mutation(folders);
        fx.toast = Some("已删除文件夹（文献已保留）".into());
    }

    /// 将更新后的文件夹集合写入真实 SQLite 或内存快照并刷新视图投影。
    fn persist_folders_mutation(&mut self, folders: Vec<FolderSnapshot>) {
        if let Some(svc) = &mut self.library {
            for f in folders {
                svc.upsert_folder(f);
            }
            let _ = svc.save_incremental();
            self.sync_undo_flags(true, false);
        } else {
            self.push_memory_undo();
            self.memory_ws.folders = folders;
            self.memory_ws = normalize_workspace(self.memory_ws.clone());
            self.mark_memory_dirty();
        }
        self.rebuild_projection();
    }
}

/// 解析拖放落点对应的 `(目标父目录 ID, 同级插入锚点 ID)`（`None` 表示插入该父级末尾）。
fn resolve_drop_target(
    folders: &[FolderSnapshot],
    source_id: &str,
    target_id: Option<&str>,
    mode: FolderDropMode,
) -> Option<(String, Option<String>)> {
    if mode == FolderDropMode::RootEnd {
        return Some((String::new(), None));
    }
    let tid = target_id?;
    let target = folders.iter().find(|f| f.id == tid && f.deleted_at.is_none())?;
    match mode {
        FolderDropMode::Inside => Some((target.id.clone(), None)),
        FolderDropMode::Before => Some((target.parent_id.clone(), Some(target.id.clone()))),
        FolderDropMode::After => {
            let siblings = sorted_sibling_ids(folders, &target.parent_id, Some(source_id));
            let next = siblings.iter().position(|id| id == tid).and_then(|pos| siblings.get(pos + 1)).cloned();
            Some((target.parent_id.clone(), next))
        }
        FolderDropMode::RootEnd => Some((String::new(), None)),
    }
}

/// 更新源文件夹的 `parent_id` 并按目标位置重新编排同级 `sort_index`。
fn reorder_siblings(
    folders: &mut [FolderSnapshot],
    source_id: &str,
    new_parent: &str,
    insert_before: Option<&str>,
    now: i64,
) {
    let mut order = sorted_sibling_ids(folders, new_parent, Some(source_id));
    let pos = insert_before
        .and_then(|anchor| order.iter().position(|id| id == anchor))
        .unwrap_or(order.len());
    order.insert(pos, source_id.to_owned());
    for f in folders.iter_mut() {
        if f.id == source_id {
            f.parent_id = new_parent.to_owned();
            f.updated_at = now;
        }
    }
    for (idx, id) in order.iter().enumerate() {
        if let Some(f) = folders.iter_mut().find(|f| &f.id == id) {
            f.sort_index = idx as i64;
            f.updated_at = now;
        }
    }
}

/// 返回指定父目录下按 `(sort_index, name)` 排序的活跃子文件夹 ID 列表。
fn sorted_sibling_ids(folders: &[FolderSnapshot], parent_id: &str, exclude: Option<&str>) -> Vec<String> {
    let mut list: Vec<&FolderSnapshot> = folders
        .iter()
        .filter(|f| f.deleted_at.is_none() && f.parent_id == parent_id && exclude != Some(f.id.as_str()))
        .collect();
    list.sort_by(|a, b| a.sort_index.cmp(&b.sort_index).then_with(|| a.name.cmp(&b.name)));
    list.into_iter().map(|f| f.id.clone()).collect()
}

/// 检测 `candidate_id` 是否位于 `source_id` 的后代子树中。
fn is_descendant(folders: &[FolderSnapshot], source_id: &str, candidate_id: &str) -> bool {
    let mut cur = candidate_id;
    let mut hops = 0usize;
    while !cur.is_empty() && hops <= folders.len() {
        if cur == source_id {
            return true;
        }
        cur = folders.iter().find(|f| f.id == cur).map(|f| f.parent_id.as_str()).unwrap_or("");
        hops += 1;
    }
    false
}
