//! 将工作区菜单、分栏和焦点接入文库与阅读器。

#[path = "workspace_transfers.rs"]
mod transfers;

use crate::projection::project_paper_row;
use crate::state::{AppState, DispatchEffects};
use litboard_types::PaperId;
use litboard_ui::settings_state::NewLibraryTabLocation;
use litboard_ui::{LibraryLocation, LibraryScope, WorkspaceAction, WorkspaceTab};

impl AppState {
    /// 分发工作区操作。
    pub(crate) fn dispatch_workspace(&mut self, action: WorkspaceAction, fx: &mut DispatchEffects) {
        match action {
            WorkspaceAction::NewLibrary => self.new_library_tab(),
            WorkspaceAction::DuplicateLibrary(tab) => self.duplicate_library_tab(&tab),
            WorkspaceAction::OpenLocation(location) => { self.open_library_location(location); }
            WorkspaceAction::NavigateLocation(location) => self.navigate_library_location(location),
            WorkspaceAction::Select(tab) => self.focus_workspace_tab(&tab),
            WorkspaceAction::SortLibrary(sort) => {
                self.view.table_sort = sort;
                self.view.search_sort_override = sort.is_some() && !self.view.search_query.trim().is_empty();
                self.rebuild_focused_library();
            }
            WorkspaceAction::Cycle(step) => {
                if let Some(tab) = self.view.workspace.cycle_target(step) { self.focus_workspace_tab(&tab); }
            }
            WorkspaceAction::TogglePinned(tab) => {
                let pinned = self.view.workspace.is_pinned(&tab);
                self.view.workspace.set_pinned(&tab, !pinned);
            }
            WorkspaceAction::Move { tab, pane, drop } => {
                self.view.workspace.move_tab(&tab, pane, drop);
                self.sync_workspace_focus();
            }
            WorkspaceAction::AdvancedSearchInNewTab => self.open_advanced_search_tab(),
            WorkspaceAction::OpenPaper(id) => self.open_workspace_paper(&id, fx),
            action => self.dispatch_workspace_content(action, fx),
        }
    }

    /// 打开附件或分发标签关闭。
    fn dispatch_workspace_content(&mut self, action: WorkspaceAction, fx: &mut DispatchEffects) {
        match action {
            WorkspaceAction::OpenPapers(ids) => {
                for id in ids { self.open_workspace_paper(&id, fx); }
            }
            WorkspaceAction::OpenReader { paper_id, file_id } => self.handle_open_attachment(&paper_id, &file_id, fx),
            WorkspaceAction::OpenNote { paper_id, note_id } => self.open_workspace_note(paper_id.as_ref(), &note_id, fx),
            WorkspaceAction::SaveNote { paper_id, note_id } => { self.save_workspace_note(paper_id.as_ref(), &note_id, fx); }
            WorkspaceAction::DiscardNoteDraft { paper_id, note_id } => self.discard_workspace_note_draft(paper_id.as_ref(), &note_id),
            WorkspaceAction::DropPapersIntoNote { paper_id, note_id, papers } =>
                self.drop_papers_into_note(paper_id.as_ref(), &note_id, &papers, fx),
            action => self.dispatch_workspace_close(action, fx),
        }
    }

    /// 按偏好新建空白或同目录库标签。
    fn new_library_tab(&mut self) {
        let location = self.view.workspace.recent_library()
            .filter(|_| self.view.settings.new_library_tab_location == NewLibraryTabLocation::LastLocation)
            .map_or(LibraryLocation::Scope(LibraryScope::All), |id| self.view.library_location(id));
        self.open_library_location(location);
    }

    /// 新建标签并载入目标目录。
    pub(crate) fn open_library_location(&mut self, location: LibraryLocation) -> u64 {
        let id = self.view.workspace.add_library();
        self.view.mount_library(Some(id));
        self.set_library_location(location);
        self.dismiss_alternate_workspace();
        self.sync_workspace_focus();
        id
    }

    /// 设置库标签的新位置及选中策略。
    fn set_library_location(&mut self, location: LibraryLocation) {
        self.view.library_allow_empty_selection = matches!(location, LibraryLocation::Folder(_));
        match location {
            LibraryLocation::Scope(scope) => self.view.scope = scope,
            LibraryLocation::Folder(folder) => {
                self.view.scope = LibraryScope::All;
                self.view.selected_folder = Some(folder.clone());
                self.view.folder_has_focus = true;
                self.view.folder_focus_id = Some(folder.clone());
                self.view.folder_selection_anchor = Some(folder);
            }
        }
    }

    /// 复用最近的库标签并清理旧位置的条件。
    fn navigate_library_location(&mut self, location: LibraryLocation) {
        let Some(id) = self.view.workspace.recent_library() else {
            self.open_library_location(location);
            return;
        };
        let tab = WorkspaceTab::Library(id);
        let background = self.view.workspace.library_in_other_pane(id)
            && self.view.active_tab_id.is_some();
        self.view.mount_library(Some(id));
        self.navigate_mounted_library(id, location);
        if background { self.view.workspace.reveal(&tab); } else { self.view.workspace.select(&tab); }
        self.dismiss_alternate_workspace();
        self.sync_workspace_focus();
    }

    /// 重置变更的位置，并恢复同一行的焦点。
    fn navigate_mounted_library(&mut self, id: u64, location: LibraryLocation) {
        if self.view.library_location(id) == location && self.view.selected_folders.is_empty() {
            self.view.folder_has_focus = matches!(location, LibraryLocation::Folder(_));
            return;
        }
        self.reset_filters();
        self.view.result_view = litboard_ui::ResultViewMode::Papers;
        self.view.selected_row = None;
        self.view.library_selected_id = None;
        self.view.library_scroll = Default::default();
        self.view.library_view_version = self.view.library_view_version.wrapping_add(1);
        self.set_library_location(location);
        self.rebuild_library_rows();
    }

    /// 复制指定库标签的浏览和选区。
    fn duplicate_library_tab(&mut self, tab: &WorkspaceTab) {
        let WorkspaceTab::Library(id) = tab else { return };
        let Some(snapshot) = self.view.library_tab_snapshot(*id) else { return };
        let target = self.view.workspace.add_library();
        self.view.restore_library_tab(target, snapshot);
        self.dismiss_alternate_workspace();
        self.sync_workspace_focus();
    }

    /// 在独立库标签打开现有查询构建器。
    fn open_advanced_search_tab(&mut self) {
        if let Some(id) = self.view.workspace.recent_library() {
            self.duplicate_library_tab(&WorkspaceTab::Library(id));
        } else {
            self.open_library_location(LibraryLocation::Scope(LibraryScope::All));
        }
        self.view.gov.query_builder_open = true;
    }

    /// 打开文献附件或在新库标签定位。
    fn open_workspace_paper(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == id && p.deleted_at.is_none()) else { return };
        if self.preferred_reader_attachment(paper).is_some() || self.is_reader_sample(paper) {
            self.open_paper_reader(id, fx);
            self.on_reader_opened(id);
        } else {
            self.open_library_location(LibraryLocation::Scope(LibraryScope::All));
            self.handle_select_paper(Some(id.clone()));
        }
    }

    /// 返回最近的库标签，缺失时新建。
    pub(crate) fn return_to_library(&mut self) {
        if let Some(id) = self.view.workspace.recent_library() {
            self.focus_workspace_tab(&WorkspaceTab::Library(id));
        } else {
            self.open_library_location(LibraryLocation::Scope(LibraryScope::All));
        }
    }

    /// 切换到已有窗格的标签。
    pub(crate) fn focus_workspace_tab(&mut self, tab: &WorkspaceTab) {
        if self.view.workspace.active() == Some(tab) && !self.view.graph_view.open
            && !self.view.integrations.discovery.open { return; }
        if self.view.workspace.select(tab) {
            self.dismiss_alternate_workspace();
            self.sync_workspace_focus();
        }
    }

    /// 在当前窗格显示阅读器。
    pub(crate) fn activate_reader(&mut self, id: String) {
        self.view.workspace.open(WorkspaceTab::Reader(id));
        self.dismiss_alternate_workspace();
        self.sync_workspace_focus();
    }

    /// 退出独立调研或引文图视图。
    pub(crate) fn dismiss_alternate_workspace(&mut self) {
        self.view.graph_view.open = false;
        self.view.integrations.discovery.open = false;
    }

    /// 更新焦点对应的库视图、阅读和详情。
    pub(crate) fn sync_workspace_focus(&mut self) {
        let previous = self.view.active_tab_id.clone();
        let mounted = self.view.mounted_library();
        let next = match self.view.workspace.active() {
            Some(WorkspaceTab::Reader(id)) => Some(id.clone()),
            _ => None,
        };
        let library = self.view.workspace.recent_library();
        if previous != next || mounted != library {
            self.view.detail_editing = false;
            self.view.detail_drawer_open = false;
            self.view.reader_workbench.inline_text_focused = false;
        }
        if previous != next {
            self.view.reader_workbench.find_state = next.as_deref()
                .and_then(|id| self.view.reader_tabs.iter().find(|tab| tab.id == id))
                .map_or_else(Default::default, |tab| tab.find.clone());
        }
        self.view.active_tab_id = next;
        self.view.mount_library(library);
        if self.view.library_stale { self.rebuild_library_rows(); }
        self.sync_reader_paper();
        self.sync_selected_paper_extras();
        self.refresh_attachment_local_flags();
    }

    /// 投影焦点阅读附件所属文献。
    pub(crate) fn sync_reader_paper(&mut self) {
        let paper_id = match self.view.workspace.active() {
            Some(WorkspaceTab::Note { paper_id, .. }) => paper_id.as_ref(),
            _ => self.view.active_tab_id.as_deref()
                .and_then(|id| self.view.reader_tabs.iter().find(|tab| tab.id == id))
                .map(|tab| &tab.paper_id),
        };
        self.view.reader_paper = paper_id.and_then(|id| self.workspace_ref().papers.iter()
            .find(|paper| &paper.id == id && paper.deleted_at.is_none())).map(project_paper_row);
    }

    /// 渲染前刷新所有可见库标签。
    pub(crate) fn refresh_workspace_libraries(&mut self) {
        let mounted = self.view.mounted_library();
        for id in self.view.workspace.visible_libraries() {
            self.view.mount_library(Some(id));
            if self.view.library_stale { self.rebuild_library_rows(); }
        }
        self.view.mount_library(mounted);
    }
}
