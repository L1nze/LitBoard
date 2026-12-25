//! 目录并集、文献范围选择与拖动动作的专属分发。

use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_types::PaperId;
use litboard_ui::{FolderItemView, LibraryScope, SelectionAction};
use std::collections::BTreeSet;

impl AppState {
    /// 分发目录和文献多选、拖放归档及回收站动作。
    pub(super) fn dispatch_selection_action(
        &mut self,
        action: SelectionAction,
        fx: &mut DispatchEffects,
    ) {
        match action {
            SelectionAction::Folder {
                id,
                additive,
                range,
            } => self.extend_folder_selection(id, additive, range),
            SelectionAction::Paper {
                id,
                additive,
                range,
            } => self.select_paper_row(id, additive, range),
            SelectionAction::MoveFolders {
                source_ids,
                target_id,
                mode,
            } => self.handle_move_folders(&source_ids, target_id.as_deref(), mode, fx),
            SelectionAction::DropPapersToFolder {
                ids,
                folder,
                remove_from,
            } => self.drop_papers_to_folder(&ids, &folder, remove_from.as_deref(), fx),
            SelectionAction::RequestTrashPapers(ids) => self.request_drag_trash(&ids),
            action => self.dispatch_sidebar_action(action, fx),
        }
    }

    /// 分发侧栏确认、导入及范围图谱。
    fn dispatch_sidebar_action(&mut self, action: SelectionAction, fx: &mut DispatchEffects) {
        match action {
            SelectionAction::RequestDeleteFolders(roots) => self.request_folder_deletion(&roots),
            SelectionAction::DeleteFolders { roots, targets } => self.delete_folder_subtrees(&roots, Some(&targets), fx),
            SelectionAction::ImportFolderInto(target) => self.request_folder_import(target, fx),
            SelectionAction::RequestTrashScope { permanent } => self.request_trash_scope(permanent, fx),
            SelectionAction::OpenScopeGraph(scope) => self.open_scope_graph(scope, fx),
            _ => unreachable!("非侧栏操作"),
        }
    }

    /// 用内置视图的活跃文献作为引文种子。
    fn open_scope_graph(&mut self, scope: LibraryScope, fx: &mut DispatchEffects) {
        let ids = self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none() && crate::projection::matches_scope(p, scope))
            .map(|p| p.id.to_string()).collect();
        self.dispatch_integration(litboard_ui::IntegrationAction::OpenCitationGraphForPapers(ids), fx);
    }

    /// 普通单选使用直接目录成员，清除修饰键选区。
    pub(super) fn select_single_folder(&mut self, id: Option<String>) {
        self.clear_folder_selection();
        self.view.selected_folder = id.filter(|id| self.view.folders.iter().any(|f| &f.id == id));
        self.view.folder_selection_anchor = self.view.selected_folder.clone();
        self.view.folder_focus_id = self.view.selected_folder.clone();
        self.finish_folder_selection();
        self.maybe_auto_refresh_visible_ranks();
    }

    /// 清空目录选区、主目录、选择锚点及焦点。
    pub(crate) fn clear_folder_selection(&mut self) {
        self.view.selected_folder = None;
        self.view.selected_folders.clear();
        self.view.folder_selection_order.clear();
        self.view.folder_selection_anchor = None;
        self.view.folder_focus_id = None;
        self.view.folder_has_focus = false;
    }

    /// 清空文献勾选集合及范围选择锚点。
    pub(crate) fn clear_paper_selection(&mut self) {
        self.view.gov.checked_ids.clear();
        self.view.paper_selection_anchor = None;
    }

    /// 重建投影时剔除已失效目录选区。
    pub(crate) fn reconcile_folder_selection(&mut self) {
        let view = &self.view;
        if view.selected_folder.is_none() && view.selected_folders.is_empty()
            && view.folder_selection_anchor.is_none() && view.folder_focus_id.is_none() { return; }
        let active: BTreeSet<_> = self.workspace_ref().folders.iter().filter(|f| f.deleted_at.is_none())
            .map(|f| f.id.clone()).collect();
        let view = &mut self.view;
        view.selected_folders.retain(|id| active.contains(id));
        view.folder_selection_order.retain(|id| view.selected_folders.contains(id));
        if view.selected_folder.as_ref().is_some_and(|id| !active.contains(id)) {
            view.selected_folder = view.folder_selection_order.first().cloned();
        }
        if view.folder_selection_anchor.as_ref().is_some_and(|id| !active.contains(id)) {
            view.folder_selection_anchor = None;
        }
        if view.folder_focus_id.as_ref().is_some_and(|id| !active.contains(id)) {
            view.folder_focus_id = view.selected_folder.clone();
            view.folder_has_focus &= view.folder_focus_id.is_some();
        }
    }

    /// Ctrl 切换、Shift 取可见区间，主目录与多选顺序独立维护。
    fn extend_folder_selection(&mut self, id: String, additive: bool, range: bool) {
        self.return_to_library();
        if !additive && !range { self.select_single_folder(Some(id)); return; }
        let visible = visible_folders(&self.view.folders, &self.view.expanded_folders);
        if !visible.contains(&id) { return; }
        let view = &mut self.view;
        let mut chosen = view.folder_selection_order.clone();
        if chosen.is_empty() { chosen.extend(view.selected_folder.clone()); }
        if range {
            let anchor = view.folder_selection_anchor.as_ref().or(view.selected_folder.as_ref());
            let span = range_ids(&visible, anchor, &id);
            if !additive { chosen.clear(); }
            add_visible_span(&mut chosen, &visible, span);
        } else {
            if let Some(idx) = chosen.iter().position(|item| item == &id) { chosen.remove(idx); }
            else { chosen.push(id.clone()); }
            view.folder_selection_anchor = Some(id.clone());
        }
        view.folder_focus_id = Some(id);
        view.selected_folder = chosen.first().cloned();
        view.selected_folders = chosen.iter().cloned().collect();
        view.folder_selection_order = chosen;
        self.finish_folder_selection();
    }

    /// 完成目录选择后更新筛选范围、焦点及文献列表。
    fn finish_folder_selection(&mut self) {
        if self.view.selected_folder.is_some() {
            self.view.scope = LibraryScope::All;
        }
        self.clear_paper_selection();
        self.view.folder_has_focus = self.view.folder_focus_id.is_some();
        self.rebuild_focused_library();
    }

    /// 文献范围取当前排序后的主行 ID，展开附件不进入勾选。
    fn select_paper_row(&mut self, id: PaperId, additive: bool, range: bool) {
        let view = &mut self.view;
        let Some(target) = view.visible_papers.iter().position(|p| p.id == id) else { return; };
        if !additive { view.gov.checked_ids.clear(); }
        if range {
            let anchor = view.paper_selection_anchor.get_or_insert_with(|| id.clone());
            let start = view.visible_papers.iter().position(|p| &p.id == anchor).unwrap_or(target);
            view.gov.checked_ids.extend(view.visible_papers[start.min(target)..=start.max(target)].iter().map(|p| p.id.clone()));
        } else {
            view.paper_selection_anchor = Some(id.clone());
            if !view.gov.checked_ids.remove(&id) { view.gov.checked_ids.insert(id.clone()); }
        }
        self.handle_select_paper(Some(id));
    }

    /// 拖动到回收站冻结载荷并沿用现有删除确认。
    fn request_drag_trash(&mut self, ids: &[PaperId]) {
        let targets: Vec<_> = self
            .workspace_ref()
            .papers
            .iter()
            .filter(|p| p.deleted_at.is_none() && ids.contains(&p.id))
            .map(|p| p.id.clone())
            .collect();
        if !targets.is_empty() {
            self.view.gov.paper_delete = Some((false, targets));
        }
    }

    /// 拖放目标优先，归档多个文献在同一撤销项中保存。
    fn drop_papers_to_folder(
        &mut self,
        ids: &[PaperId],
        folder: &str,
        remove_from: Option<&str>,
        fx: &mut DispatchEffects,
    ) {
        if !folder.is_empty() && !self.workspace_ref().folders.iter().any(|f| f.id == folder && f.deleted_at.is_none()) { return; }
        self.with_history_group("paper_folder_drop", |app| {
            let mut updated = 0;
            for id in ids {
                let Some(mut p) = app.find_paper_clone(id).filter(|p| p.deleted_at.is_none()) else { continue; };
                if !update_folder_memberships(&mut p.folder_ids, folder, remove_from) { continue; }
                p.updated_at = now_millis();
                app.upsert_paper_quiet(p);
                updated += 1;
            }
            if app.commit_governance(fx) { fx.toast = Some(format!("已更新 {updated} 篇文献的目录归属")); }
        });
    }
}

/// Shift 只移除拖动起始时冻结的单一来源目录。
fn update_folder_memberships(ids: &mut Vec<String>, target: &str, source: Option<&str>) -> bool {
    let before = ids.clone();
    if target.is_empty() {
        ids.clear();
    } else {
        if !ids.iter().any(|id| id == target) { ids.push(target.to_owned()); }
        if let Some(source) = source.filter(|source| *source != target) { ids.retain(|id| id != source); }
    }
    *ids != before
}

/// 剔除不可见的已选目录，将可见区间追加到选区。
fn add_visible_span(chosen: &mut Vec<String>, visible: &[String], span: Vec<String>) {
    chosen.retain(|item| visible.contains(item));
    for item in span {
        if !chosen.contains(&item) { chosen.push(item); }
    }
}

/// 与侧栏递归渲染保持同一可见树序，折叠分支不进入区间。
fn visible_folders(folders: &[FolderItemView], expanded: &BTreeSet<String>) -> Vec<String> {
    /// 递归遍历已展开的文件夹，按树序收集可见节点。
    fn visit(
        folders: &[FolderItemView],
        expanded: &BTreeSet<String>,
        parent: &str,
        out: &mut Vec<String>,
    ) {
        for folder in folders.iter().filter(|f| f.parent_id == parent) {
            out.push(folder.id.clone());
            if expanded.contains(&folder.id) {
                visit(folders, expanded, &folder.id, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(folders, expanded, "", &mut out);
    out
}

/// 截取可见目录中从选择锚点到目标的闭区间。
fn range_ids(visible: &[String], anchor: Option<&String>, target: &String) -> Vec<String> {
    let Some(end) = visible.iter().position(|id| id == target) else {
        return Vec::new();
    };
    let start = anchor
        .and_then(|a| visible.iter().position(|id| id == a))
        .unwrap_or(end);
    visible[start.min(end)..=start.max(end)].to_vec()
}
