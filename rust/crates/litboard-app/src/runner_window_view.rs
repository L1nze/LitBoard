//! 保留各窗导航和面板，只交换进程范围的运行状态。

use super::{LitBoardApp, WindowEntry};
use crate::app_settings::LayoutPreferences;
use litboard_ui::settings_state::TabTitleFormat;
use litboard_ui::{UiViewState, WorkspaceTab};
use std::mem::swap;

impl LitBoardApp {
    /// 将指定窗口的视图装配到共享应用状态。
    pub(in crate::runner) fn mount_workspace_window(&mut self, id: u64) {
        if id == self.windows.mounted { return; }
        let Some(entry) = self.windows.entries.get_mut(&id) else { return };
        let Some(mut next) = entry.view.take() else { return };
        let first_mount = !std::mem::replace(&mut entry.initialized, true);
        let old = self.windows.entries.get_mut(&self.windows.mounted).expect("当前窗口已注册");
        swap_shared_view(&mut self.state.view, &mut next);
        old.view = Some(std::mem::replace(&mut self.state.view, next));
        self.windows.mounted = id;
        self.reconcile_window_readers();
        if first_mount {
            self.restore_window_notes();
            self.state.sync_workspace_focus();
        }
    }

    /// 为新窗口继承来源面板、列布局和检索模式。
    pub(super) fn fresh_window_view(&self) -> UiViewState {
        let source = &self.state.view;
        let mut next = crate::state_init::default_view_state(self.state.credentials.backend_name());
        LayoutPreferences::capture(source).restore(&mut next);
        next.right_panel = source.right_panel;
        next.fulltext_enabled = source.fulltext_enabled;
        next.language = source.language;
        next.demo_mode = source.demo_mode;
        next.library_stale = true;
        next
    }

    /// 后台打开失败后同步各窗口的标签树。
    fn reconcile_window_readers(&mut self) {
        let view = &mut self.state.view;
        let tabs: Vec<_> = view.workspace.all_tabs().into_iter().filter(|tab| {
            matches!(tab, WorkspaceTab::Reader(id) if !view.reader_tabs.iter().any(|r| &r.id == id))
        }).collect();
        if tabs.is_empty() { return; }
        for tab in tabs { view.workspace.close(&tab); }
        self.state.sync_workspace_focus();
    }

    /// 从当前库恢复独立笔记，移除重复或已删除条目。
    pub(super) fn restore_window_notes(&mut self) {
        for tab in self.state.view.workspace.all_tabs() {
            let WorkspaceTab::Note { paper_id, note_id } = &tab else { continue };
            let duplicate = self.windows.entries.values().any(|entry| {
                entry.view.as_ref().is_some_and(|other| other.workspace.contains(&tab))
            });
            if duplicate || !self.state.restore_workspace_note(paper_id.as_ref(), note_id) {
                self.state.view.workspace.close(&tab);
            }
        }
    }

    /// 重建其他窗口改动造成过期的本地文献投影。
    pub(in crate::runner) fn refresh_window_projection(&mut self) {
        let before = self.state.projection_generation;
        let entry = self.windows.entries.get_mut(&self.windows.mounted).expect("当前窗口已注册");
        let shared_changed = entry.generation != before;
        if shared_changed {
            self.state.view.invalidate_other_libraries();
            self.state.view.library_stale = true;
        }
        self.state.refresh_workspace_libraries();
        if shared_changed {
            self.state.refresh_workspace_notes();
            self.state.sync_selected_paper_extras();
        }
        entry.generation = self.state.projection_generation;
        self.refresh_window_reader_labels();
    }

    /// 缓存当前工作区的阅读标签标题。
    fn refresh_window_reader_labels(&mut self) {
        let view = &self.state.view;
        let format = view.settings.tab_title_format;
        let readers: Vec<_> = view.reader_tabs.iter().filter(|r| view.workspace.contains(&WorkspaceTab::Reader(r.id.clone()))).collect();
        let entry = self.windows.entries.get_mut(&self.windows.mounted).expect("当前窗口已注册");
        if reader_labels_current(entry, view, &readers, self.state.projection_generation) { return; }
        entry.reader_labels = Some((self.state.projection_generation, format));
        let workspace = self.state.workspace_ref();
        self.state.view.workspace_reader_labels = readers.into_iter().map(|tab| {
            let paper = workspace.papers.iter().find(|p| p.id == tab.paper_id);
            (tab.id.clone(), reader_title(format, paper, tab))
        }).collect();
    }

    /// 在新原生滚动区域复用阅读进度及选区。
    pub(super) fn relocate_reader_scroll(&mut self, tab: &WorkspaceTab) {
        let WorkspaceTab::Reader(id) = tab else { return };
        if let Some(reader) = self.state.view.reader_tabs.iter_mut().find(|reader| &reader.id == id) {
            reader.pdf_scroll_area = None;
            if reader.pending_scroll_to_page.is_none() { reader.pending_pdf_scroll = Some(reader.scroll_y); }
        }
        if let Some(epub) = self.state.view.reader_workbench.epub_views.get_mut(id) {
            epub.pending_scroll_para.get_or_insert(epub.visible_para);
        }
    }
}

/// 检查标题格式、文献版本和标签集合。
fn reader_labels_current(entry: &WindowEntry, view: &UiViewState, readers: &[&litboard_ui::ReaderTabView], generation: u64) -> bool {
    entry.reader_labels == Some((generation, view.settings.tab_title_format))
        && view.workspace_reader_labels.len() == readers.len()
        && readers.iter().all(|tab| view.workspace_reader_labels.contains_key(&tab.id))
}

/// 根据真实题录和附件选择阅读标签名称。
fn reader_title(format: TabTitleFormat, paper: Option<&litboard_model::PaperSnapshot>, tab: &litboard_ui::ReaderTabView) -> String {
    let Some(paper) = paper else { return tab.title.clone() };
    if format == TabTitleFormat::Filename {
        return paper.attachments.iter().find(|a| a.id.as_str() == tab.attachment_id && !a.file_name.is_empty())
            .map_or_else(|| tab.title.clone(), |a| a.file_name.clone());
    }
    let author = paper.authors.first().map(String::as_str).unwrap_or_default();
    let year = paper.year.map(|y| y.to_string()).unwrap_or_default();
    let fields = if format == TabTitleFormat::AuthorYearTitle { [author, &year, &paper.title] }
        else { [&paper.title, author, &year] };
    let title = fields.into_iter().filter(|value| !value.trim().is_empty()).collect::<Vec<_>>().join(" · ");
    if title.is_empty() { tab.title.clone() } else { title }
}

/// 随应用共享阅读资源、AI、设置和后台任务状态。
fn swap_shared_view(a: &mut UiViewState, b: &mut UiViewState) {
    swap(&mut a.reader_tabs, &mut b.reader_tabs);
    swap(&mut a.reader_workbench.epub_views, &mut b.reader_workbench.epub_views);
    swap(&mut a.reader_workbench.sidebar_outline, &mut b.reader_workbench.sidebar_outline);
    swap(&mut a.reader_workbench.sidebar_thumbs, &mut b.reader_workbench.sidebar_thumbs);
    swap(&mut a.integrations, &mut b.integrations);
    swap(&mut a.integrations.discovery, &mut b.integrations.discovery);
    swap(&mut a.settings, &mut b.settings);
    swap(&mut a.sync_dialogs, &mut b.sync_dialogs);
    swap(&mut a.agent, &mut b.agent);
    swap(&mut a.agent.notes_extra, &mut b.agent.notes_extra);
    swap(&mut a.theme_preset, &mut b.theme_preset);
    swap(&mut a.appearance, &mut b.appearance);
    swap(&mut a.language, &mut b.language);
    swap(&mut a.update_status_text, &mut b.update_status_text);
    swap(&mut a.sync_status, &mut b.sync_status);
    swap(&mut a.dirty, &mut b.dirty);
    swap(&mut a.can_undo, &mut b.can_undo);
    swap(&mut a.can_redo, &mut b.can_redo);
    swap(&mut a.folders, &mut b.folders);
    swap(&mut a.tags, &mut b.tags);
    swap(&mut a.stats, &mut b.stats);
    swap(&mut a.annotation_tags, &mut b.annotation_tags);
    swap(&mut a.annotation_pages, &mut b.annotation_pages);
    swap(&mut a.gov.saved_searches, &mut b.gov.saved_searches);
    swap(&mut a.gov.all_active_refs, &mut b.gov.all_active_refs);
    swap(&mut a.gov.bibkey_choices, &mut b.gov.bibkey_choices);
}
