//! 将原生窗口动作、标签移动和关闭撤销接入应用分发。

use super::LitBoardApp;
use crate::state::DispatchEffects;
use cpui::Ui;
use litboard_types::PaperId;
use litboard_ui::{LibraryLocation, ResultViewMode, UiAction, WorkspaceAction as Action, WorkspaceTab};

impl LitBoardApp {
    /// 分发需要窗口句柄的动作。
    pub(in crate::runner) fn dispatch_window_action(&mut self, ui: &mut Ui<'_>, action: UiAction) -> DispatchEffects {
        match action {
            UiAction::Workspace(action) => self.dispatch_workspace_window(ui, action),
            UiAction::ConfirmQuit if !self.is_last_workspace_window() && !self.windows.session.quit_all => {
                if self.confirm_workspace_only() { ui.close_window(); }
                DispatchEffects::default()
            }
            UiAction::ConfirmQuit => self.confirm_workspace_quit(),
            UiAction::CancelQuit => {
                self.windows.session.quit_all = false;
                self.clear_workspace_close_notice();
                self.state.dispatch(UiAction::CancelQuit)
            }
            UiAction::OpenPaperReader(id) => self.open_reader_window(ui, ReaderOpen::Paper(id), false),
            UiAction::OpenAttachment { paper_id, attachment_id } => {
                self.open_reader_window(ui, ReaderOpen::Attachment(paper_id, attachment_id), false)
            }
            UiAction::OpenSearchHit(hit) if self.state.view.result_view == ResultViewMode::Notes =>
                self.open_note_window(ui, hit.paper_id, hit.entity_id, false),
            action => self.state.dispatch(action),
        }
    }

    /// 分派窗口命令，其他工作区动作沿用应用状态。
    fn dispatch_workspace_window(&mut self, ui: &mut Ui<'_>, action: Action) -> DispatchEffects {
        match action {
            Action::DetachTab(tab) => self.move_workspace_tab(ui, &tab, self.target_at_pointer(ui), true),
            Action::MoveToNewWindow(tab) => self.move_workspace_tab(ui, &tab, None, false),
            Action::MoveToWindow { tab, window } => self.move_workspace_tab(ui, &tab, Some(window), false),
            Action::OpenPaper(id) => self.open_reader_window(ui, ReaderOpen::Paper(id), false),
            Action::OpenPaperInNewWindow(id) => self.open_reader_window(ui, ReaderOpen::Paper(id), true),
            Action::OpenReader { paper_id, file_id } => self.open_reader_window(ui, ReaderOpen::Attachment(paper_id, file_id), false),
            Action::OpenReaderInNewWindow { paper_id, file_id } => self.open_reader_window(ui, ReaderOpen::Attachment(paper_id, file_id), true),
            Action::OpenPapers(ids) => self.open_workspace_papers(ui, ids),
            Action::NewWindow => self.with_new_workspace(ui, |_| DispatchEffects::default()),
            Action::QuitApplication => self.request_workspace_quit(),
            Action::AdvancedSearchInNewWindow => self.open_search_window(ui),
            Action::OpenLocationInNewWindow(location) => self.open_location_window(ui, location),
            Action::OpenNote { paper_id, note_id } => self.open_note_window(ui, paper_id, note_id, false),
            Action::OpenNoteInNewWindow { paper_id, note_id } => self.open_note_window(ui, paper_id, note_id, true),
            Action::ReopenClosed if self.closed_window_is_latest() => self.reopen_workspace_window(ui),
            action => self.state.dispatch(UiAction::Workspace(action)),
        }
    }

    /// 在本窗或新窗打开已核验的独立笔记。
    fn open_note_window(&mut self, ui: &mut Ui<'_>, paper_id: Option<PaperId>, note_id: String, explicit: bool) -> DispatchEffects {
        let tab = WorkspaceTab::Note { paper_id: paper_id.clone(), note_id: note_id.clone() };
        if let Some(owner) = self.owner_of_tab(&tab) {
            return self.show_existing_tab(ui, owner, &tab, explicit);
        }
        let open = |app: &mut Self| app.state.dispatch(UiAction::Workspace(Action::OpenNote { paper_id, note_id }));
        if explicit || self.state.view.settings.open_note_in_window { self.with_new_workspace(ui, open) }
        else { open(self) }
    }

    /// 在独立工作区打开指定目录。
    fn open_location_window(&mut self, ui: &mut Ui<'_>, location: LibraryLocation) -> DispatchEffects {
        self.with_new_workspace(ui, |app| {
            let view = &mut app.state.view;
            let previous = view.workspace.recent_library();
            let id = app.state.open_library_location(location);
            if let Some(previous) = previous.filter(|previous| *previous != id) {
                app.state.view.workspace.close(&WorkspaceTab::Library(previous));
                app.state.view.take_library_tab(previous);
            }
            DispatchEffects::default()
        })
    }

    /// 新窗口复用来源的检索词和结构化条件。
    fn open_search_window(&mut self, ui: &mut Ui<'_>) -> DispatchEffects {
        let view = &self.state.view;
        let (query, rows) = (view.search_query.clone(), view.gov.query_rows.clone());
        self.with_new_workspace(ui, |app| {
            let fx = app.state.dispatch(UiAction::SearchChanged(query));
            app.state.view.gov.query_rows = rows;
            app.state.view.gov.query_builder_open = true;
            fx
        })
    }

    /// 运行新窗初始化动作并回到发出命令的帧。
    fn with_new_workspace(&mut self, ui: &mut Ui<'_>, setup: impl FnOnce(&mut Self) -> DispatchEffects) -> DispatchEffects {
        let mut fx = DispatchEffects::default();
        if !self.flush_window_drafts(&mut fx) { return fx; }
        let source = self.windows.mounted;
        let target = self.open_workspace_window(ui, self.fresh_window_view(), false);
        self.mount_workspace_window(target);
        self.state.sync_workspace_focus();
        let fx = setup(self);
        self.mount_workspace_window(source);
        fx
    }

    /// 按显式操作与偏好打开阅读器，复用现有标签。
    fn open_reader_window(&mut self, ui: &mut Ui<'_>, open: ReaderOpen, explicit: bool) -> DispatchEffects {
        let new_window = explicit || (self.state.view.settings.open_reader_in_window && open.supports_window(self));
        let existing = open.existing_tab(self);
        if let Some((tab, owner)) = existing.and_then(|tab| self.owner_of_tab(&tab).map(|id| (tab, id))) {
            return self.show_existing_tab(ui, owner, &tab, explicit);
        } else if new_window {
            return self.with_new_workspace(ui, |app| app.state.dispatch(open.into_action()));
        }
        self.state.dispatch(open.into_action())
    }

    /// 打开多篇文献并沿用各自的阅读窗口归属。
    fn open_workspace_papers(&mut self, ui: &mut Ui<'_>, ids: Vec<PaperId>) -> DispatchEffects {
        let mut fx = DispatchEffects::default();
        for id in ids { fx.toast = self.open_reader_window(ui, ReaderOpen::Paper(id), false).toast.or(fx.toast); }
        fx
    }

    /// 聚焦已有标签，明确指定新窗口时移出。
    fn show_existing_tab(&mut self, ui: &mut Ui<'_>, owner: u64, tab: &WorkspaceTab, detach: bool) -> DispatchEffects {
        let source = self.windows.mounted;
        let mut fx = DispatchEffects::default();
        if !self.flush_window_drafts(&mut fx) { return fx; }
        self.mount_workspace_window(owner);
        let fx = if detach { self.move_workspace_tab(ui, tab, None, false) }
            else { self.state.dispatch(UiAction::Workspace(Action::Select(tab.clone()))) };
        self.mount_workspace_window(source);
        if owner != source && !detach { self.request_workspace_focus(ui, owner); }
        fx
    }

    /// 移动后保留共享阅读器及目标窗口选择。
    fn move_workspace_tab(&mut self, ui: &mut Ui<'_>, tab: &WorkspaceTab, target: Option<u64>, at_pointer: bool) -> DispatchEffects {
        let source = self.windows.mounted;
        let mut fx = DispatchEffects::default();
        if let Some(id) = target
            && (id == source || self.windows.entries.get(&id).is_none_or(|entry| !ui.is_window_open(entry.native)))
        { return fx; }
        if !self.flush_window_drafts(&mut fx) { return fx; }
        let Some(transfer) = self.state.take_workspace_tab(tab) else {
            fx.toast = self.state.view.status_banner.clone();
            return fx;
        };
        let target = target.unwrap_or_else(|| self.open_workspace_window(ui, self.fresh_window_view(), at_pointer));
        self.mount_workspace_window(target);
        self.state.receive_workspace_tab(transfer);
        self.relocate_reader_scroll(tab);
        self.mount_workspace_window(source);
        self.request_workspace_focus(ui, target);
        fx
    }

    /// 按关闭时间决定恢复整窗还是当前窗标签。
    fn closed_window_is_latest(&self) -> bool {
        let tab = self.state.view.workspace.last_closed_at();
        self.windows.closed.last().is_some_and(|window| tab.is_none_or(|at| window.closed_at > at))
    }

    /// 恢复窗格和有效阅读标签的原生窗口。
    fn reopen_workspace_window(&mut self, ui: &mut Ui<'_>) -> DispatchEffects {
        let mut fx = DispatchEffects::default();
        if !self.flush_window_drafts(&mut fx) { return fx; }
        let Some(closed) = self.windows.closed.pop() else { return fx };
        let mut view = self.fresh_window_view();
        let previous: Vec<_> = closed.snapshot.readers.iter().map(|reader| reader.id.clone()).collect();
        closed.snapshot.restore_view(&mut view, |reader| {
            self.owner_of_tab(&WorkspaceTab::Reader(reader.id.clone())).is_none()
                && self.state.view.reader_tabs.iter().any(|tab| tab.id == reader.id)
                && self.reader_is_current(&reader.paper_id, &reader.attachment_id)
        });
        for tab in view.workspace.all_tabs() { self.relocate_reader_scroll(&tab); }
        self.open_workspace_window(ui, view, false);
        for reader in previous { self.release_unowned_reader(&reader); }
        fx
    }

    /// 先保存窗口切换会消费的本地笔记草稿。
    pub(in crate::runner) fn flush_window_drafts(&mut self, fx: &mut DispatchEffects) -> bool {
        self.state.flush_close_drafts(fx)
    }

    /// 检查保存的阅读目标仍属于当前文献库。
    fn reader_is_current(&self, id: &PaperId, attachment: &str) -> bool {
        self.state.workspace_ref().papers.iter().any(|paper| {
            &paper.id == id && paper.deleted_at.is_none() && (attachment.is_empty() && self.state.is_reader_sample(paper)
                || paper.attachments.iter().any(|file| file.id.as_str() == attachment && matches!(file.kind.as_str(), "pdf" | "epub")))
        })
    }
}

/// 从文献或精确附件打开阅读器。
enum ReaderOpen { Paper(PaperId), Attachment(PaperId, String) }

impl ReaderOpen {
    /// 返回后端能够打开的原有单窗命令。
    fn into_action(self) -> UiAction {
        UiAction::Workspace(match self {
            Self::Paper(id) => Action::OpenPaper(id),
            Self::Attachment(paper_id, file_id) => Action::OpenReader { paper_id, file_id },
        })
    }

    /// 只用默认新窗偏好打开内置阅读格式。
    fn supports_window(&self, app: &LitBoardApp) -> bool {
        let (id, attachment) = self.target();
        app.state.workspace_ref().papers.iter().filter(|p| &p.id == id && p.deleted_at.is_none()).any(|paper| {
            if let Some(id) = attachment {
                paper.attachments.iter().any(|file| file.id.as_str() == id && matches!(file.kind.as_str(), "pdf" | "epub"))
            } else {
                app.state.is_reader_sample(paper) || app.state.preferred_reader_attachment(paper).is_some()
            }
        })
    }

    /// 定位已经打开的同一附件。
    fn existing_tab(&self, app: &LitBoardApp) -> Option<WorkspaceTab> {
        let (id, attachment) = self.target();
        let attachment = attachment.or_else(|| {
            let paper = app.state.workspace_ref().papers.iter().find(|p| &p.id == id && p.deleted_at.is_none())?;
            app.state.preferred_reader_attachment(paper).map(|file| file.id.as_str())
                .or_else(|| (app.state.is_reader_sample(paper) && paper.attachments.is_empty()).then_some(""))
        })?;
        app.state.view.reader_tabs.iter().find(|tab| &tab.paper_id == id
            && tab.attachment_id == attachment).map(|tab| WorkspaceTab::Reader(tab.id.clone()))
    }

    /// 返回文献编号及选择的附件。
    fn target(&self) -> (&PaperId, Option<&str>) {
        match self { Self::Paper(id) => (id, None), Self::Attachment(id, file) => (id, Some(file)) }
    }
}
