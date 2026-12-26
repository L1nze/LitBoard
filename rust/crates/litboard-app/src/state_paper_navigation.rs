//! 区分会离开表单的动作与后台刷新。

use litboard_ui::{SelectionAction, UiAction, WorkspaceAction};

/// 由专用关闭流程处理草稿，或忽略后台渲染动作。
pub(super) fn bypass_draft_guard(action: &UiAction) -> bool {
    use litboard_ui::ReaderAction;
    matches!(action, UiAction::ConfirmQuit | UiAction::CancelQuit
        | UiAction::ReloadLibrary | UiAction::ConfirmReloadLibrary | UiAction::CancelReloadLibrary
        | UiAction::CancelJsonRestore | UiAction::CloseReaderTab(_)
        | UiAction::Epub { action: litboard_ui::epub_reader::EpubAction::CloseTab, .. }
        | UiAction::Workspace(WorkspaceAction::SaveNote { .. } | WorkspaceAction::DiscardNoteDraft { .. }
            | WorkspaceAction::DropPapersIntoNote { .. } | WorkspaceAction::Close(_) | WorkspaceAction::CloseFocused
            | WorkspaceAction::CloseOthers(_) | WorkspaceAction::CloseLeft(_) | WorkspaceAction::CloseRight(_))
        | UiAction::Reader(ReaderAction::PollReaderJobs | ReaderAction::SyncSettings { .. }
            | ReaderAction::SyncViewport { .. } | ReaderAction::SyncCurrentPage { .. } | ReaderAction::SavePdfScroll { .. }
            | ReaderAction::EnsurePagesRendered { .. } | ReaderAction::SettleZoom { .. }))
}

/// 识别会切换编辑目标或隐藏表单的动作。
pub(super) fn leaves_paper_form(action: &UiAction) -> bool {
    matches!(action, UiAction::SelectPaper(_) | UiAction::SelectScope(_) | UiAction::SelectFolder(_)
        | UiAction::Selection(SelectionAction::Paper { .. } | SelectionAction::Folder { .. })
        | UiAction::SetStatusFilter(_) | UiAction::SetResultView(_) | UiAction::SearchChanged(_)
        | UiAction::SearchBibkeys(_) | UiAction::ClearAllFilters | UiAction::ToggleFulltextSearch
        | UiAction::ToggleTagFilter(_) | UiAction::ToggleYearFilter(_) | UiAction::SelectChartYear(_)
        | UiAction::OpenSearchHit(_) | UiAction::ShowSearchPaper(_) | UiAction::OpenPaperReader(_)
        | UiAction::OpenAttachment { .. } | UiAction::OpenPaperAtPage { .. } | UiAction::SelectTab(_)
        | UiAction::SetRightPanel(_) | UiAction::ToggleRightSidebar | UiAction::SaveNoteDrafts
        | UiAction::Workspace(WorkspaceAction::Select(_) | WorkspaceAction::NewLibrary
            | WorkspaceAction::OpenLocation(_) | WorkspaceAction::NavigateLocation(_) | WorkspaceAction::DuplicateLibrary(_)
            | WorkspaceAction::Cycle(_) | WorkspaceAction::ReopenClosed | WorkspaceAction::Move { .. }
            | WorkspaceAction::AdvancedSearchInNewTab | WorkspaceAction::OpenPaper(_) | WorkspaceAction::OpenPapers(_)
            | WorkspaceAction::OpenReader { .. } | WorkspaceAction::OpenNote { .. }))
}
