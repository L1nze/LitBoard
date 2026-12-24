//! 保存工作区导航、列和窗格状态，避免保留投影与草稿。

use crate::app_settings::LayoutPreferences;
use litboard_types::PaperId;
use litboard_ui::{LibraryTabSnapshot, ReaderTabView, RightPanelTab, UiViewState, WorkspaceLayoutSnapshot, WorkspaceTab, WorkspaceTabs};
use serde::{Deserialize, Serialize};

/// 一窗的可恢复布局和阅读目标。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowWorkspaceSnapshot {
    layout: LayoutPreferences,
    #[serde(default)]
    primary_window: bool,
    workspace: WorkspaceLayoutSnapshot,
    libraries: Vec<(u64, LibraryTabSnapshot)>,
    panel: WindowPanel,
    pub(crate) readers: Vec<WindowReaderSnapshot>,
}

/// 来自本库的阅读器标识，供重启时核验后打开。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowReaderSnapshot {
    pub(crate) id: String,
    pub(crate) paper_id: PaperId,
    pub(crate) attachment_id: String,
    #[serde(default)]
    pub(crate) fingerprint: String,
}

/// 右栏面板用稳定的偏好值序列化。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum WindowPanel { Detail, Assistant, Notes }

impl WindowWorkspaceSnapshot {
    /// 导出此窗的标签和面板偏好。
    pub(crate) fn capture(view: &UiViewState, readers: &[ReaderTabView]) -> Self {
        let panel = match view.right_panel {
            RightPanelTab::Detail => WindowPanel::Detail,
            RightPanelTab::AiAssistant => WindowPanel::Assistant,
            RightPanelTab::AnnotationsNotes => WindowPanel::Notes,
        };
        let readers = readers.iter().filter(|r| view.workspace.contains(&WorkspaceTab::Reader(r.id.clone())))
            .map(|r| WindowReaderSnapshot { id: r.id.clone(), paper_id: r.paper_id.clone(),
                attachment_id: r.attachment_id.clone(), fingerprint: String::new() }).collect();
        Self { layout: LayoutPreferences::capture(view), primary_window: view.workspace_window_id == 0, workspace: view.workspace.snapshot(),
            libraries: view.library_tab_snapshots(), panel, readers }
    }

    /// 主窗优先读取即时保存的新布局。
    pub(super) fn prefer_primary_detail_sections(&mut self, settings: &LayoutPreferences) {
        if self.primary_window { self.layout.prefer_saved_detail_sections(settings); }
    }

    /// 回放布局并丢弃无法恢复的阅读标签。
    pub(crate) fn restore_view(self, view: &mut UiViewState, keep_reader: impl Fn(&WindowReaderSnapshot) -> bool) {
        if let Some(id) = view.mounted_library() { view.take_library_tab(id); }
        view.workspace = WorkspaceTabs::restore(self.workspace);
        for tab in view.workspace.all_tabs() {
            if let WorkspaceTab::Reader(id) = &tab
                && !self.readers.iter().any(|reader| reader.id == *id && keep_reader(reader))
            { view.workspace.close(&tab); }
        }
        for (id, state) in self.libraries { view.restore_library_tab(id, state); }
        view.mount_library(view.workspace.recent_library());
        self.layout.restore(view);
        view.right_panel = match self.panel {
            WindowPanel::Detail => RightPanelTab::Detail,
            WindowPanel::Assistant => RightPanelTab::AiAssistant,
            WindowPanel::Notes => RightPanelTab::AnnotationsNotes,
        };
        view.library_stale = true;
        view.invalidate_other_libraries();
    }

    /// 取消旧版主窗首个默认库标签的隐式固定。
    pub(super) fn clear_legacy_default_pin(&mut self) {
        if self.libraries.iter().any(|(id, state)| *id == 1 && state.is_plain_all_papers()) {
            self.workspace.remove_pin(&WorkspaceTab::Library(1));
        }
    }
}
