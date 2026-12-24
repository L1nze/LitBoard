//! 保存库标签的导航和选区快照，不包含库内容。

use super::{LibraryScroll, LibraryTabState, ScrollMemory};
use crate::governance_types::QueryCondRow;
use crate::{LibraryScope, ResultViewMode, StatusFilter, UiViewState, WorkspaceTab};
use cpui::{Sort, SortDirection};
use litboard_types::PaperId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// 可恢复的库标签导航、检索、排序及选区。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryTabSnapshot {
    scope: LibraryScope,
    status_filter: StatusFilter,
    result_view: ResultViewMode,
    selected_folder: Option<String>,
    selected_folders: BTreeSet<String>,
    folder_selection_order: Vec<String>,
    folder_selection_anchor: Option<String>,
    folder_focus_id: Option<String>,
    selected_tag: Option<String>,
    selected_year: Option<i64>,
    fulltext_enabled: bool,
    expanded_paper_ids: BTreeSet<PaperId>,
    selected_id: Option<PaperId>,
    library_allow_empty_selection: bool,
    paper_selection_anchor: Option<PaperId>,
    sort: Option<(usize, bool)>,
    search_sort_override: bool,
    search_query: String,
    exact_bibkeys: BTreeSet<String>,
    table_scroll: (f32, f32),
    entities_scroll: (f32, f32),
    checked_ids: BTreeSet<PaperId>,
    query_rows: Vec<QueryCondRow>,
}

/// 复制两个等名结构间的轻量字段。
macro_rules! copy_fields {
    ($from:ident, $to:ident) => {
        $to.scope = $from.scope;
        $to.status_filter = $from.status_filter;
        $to.result_view = $from.result_view;
        $to.selected_folder = $from.selected_folder.clone();
        $to.selected_folders = $from.selected_folders.clone();
        $to.folder_selection_order = $from.folder_selection_order.clone();
        $to.folder_selection_anchor = $from.folder_selection_anchor.clone();
        $to.folder_focus_id = $from.folder_focus_id.clone();
        $to.selected_tag = $from.selected_tag.clone();
        $to.selected_year = $from.selected_year;
        $to.fulltext_enabled = $from.fulltext_enabled;
        $to.expanded_paper_ids = $from.expanded_paper_ids.clone();
        $to.library_allow_empty_selection = $from.library_allow_empty_selection;
        $to.paper_selection_anchor = $from.paper_selection_anchor.clone();
        $to.search_sort_override = $from.search_sort_override;
        $to.search_query = $from.search_query.clone();
        $to.exact_bibkeys = $from.exact_bibkeys.clone();
    };
}

impl UiViewState {
    /// 导出窗口中所有库标签的轻量状态。
    pub fn library_tab_snapshots(&self) -> Vec<(u64, LibraryTabSnapshot)> {
        self.workspace.all_tabs().into_iter().filter_map(|tab| match tab {
            WorkspaceTab::Library(id) => self.library_tab_snapshot(id).map(|state| (id, state)),
            WorkspaceTab::Reader(_) | WorkspaceTab::Note { .. } => None,
        }).collect()
    }

    /// 导出单个库标签，无需重新挂载。
    pub fn library_tab_snapshot(&self, id: u64) -> Option<LibraryTabSnapshot> {
        if self.mounted_library() != Some(id) {
            return self.library_tabs.views.get(&id).map(LibraryTabState::snapshot);
        }
        let mut state = LibraryTabSnapshot::default();
        copy_fields!(self, state);
        state.selected_id = selected_id(&self.visible_papers, self.selected_row).or_else(|| self.library_selected_id.clone());
        state.checked_ids = self.gov.checked_ids.clone();
        state.query_rows = self.gov.query_rows.clone();
        state.copy_table(self.table_sort, &self.library_scroll);
        Some(state)
    }

    /// 恢复库标签，等待生成文献投影。
    pub fn restore_library_tab(&mut self, id: u64, state: LibraryTabSnapshot) {
        let was_mounted = self.mounted_library() == Some(id);
        if was_mounted { self.mount_library(None); }
        self.library_tabs.views.insert(id, state.into_view());
        if was_mounted { self.mount_library(Some(id)); }
    }
}

impl LibraryTabState {
    /// 摘取导航与选择字段。
    fn snapshot(&self) -> LibraryTabSnapshot {
        let mut state = LibraryTabSnapshot::default();
        copy_fields!(self, state);
        state.selected_id = selected_id(&self.visible_papers, self.selected_row).or_else(|| self.library_selected_id.clone());
        state.checked_ids = self.checked_ids.clone();
        state.query_rows = self.query_rows.clone();
        state.copy_table(self.table_sort, &self.library_scroll);
        state
    }
}

impl LibraryTabSnapshot {
    /// 识别未经导航或筛选的全部文献页。
    pub fn is_plain_all_papers(&self) -> bool {
        self.scope == LibraryScope::All && self.status_filter == StatusFilter::All
            && self.result_view == ResultViewMode::Papers && self.selected_folder.is_none()
            && self.selected_folders.is_empty() && self.selected_tag.is_none() && self.selected_year.is_none()
            && self.search_query.trim().is_empty() && self.exact_bibkeys.is_empty() && self.query_rows.is_empty()
    }

    /// 保存固定排序键与列表滚动。
    fn copy_table(&mut self, sort: Option<Sort>, scroll: &LibraryScroll) {
        self.sort = sort.map(|sort| (sort.column, sort.direction == SortDirection::Descending));
        self.table_scroll = (scroll.table.x, scroll.table.y);
        self.entities_scroll = (scroll.entities.x, scroll.entities.y);
    }

    /// 生成待刷新的库投影。
    fn into_view(self) -> LibraryTabState {
        let mut view = LibraryTabState { library_stale: true, ..Default::default() };
        copy_fields!(self, view);
        view.library_selected_id = self.selected_id;
        view.checked_ids = self.checked_ids;
        view.query_rows = self.query_rows;
        view.table_sort = self.sort.map(|(index, desc)| if desc { Sort::descending(index) } else { Sort::ascending(index) });
        view.library_scroll = LibraryScroll {
            table: restore_scroll(self.table_scroll),
            entities: restore_scroll(self.entities_scroll),
        };
        view
    }
}

/// 将索引转为可恢复的稳定文献 ID。
fn selected_id(rows: &[crate::PaperRowView], row: Option<usize>) -> Option<PaperId> {
    rows.get(row?).map(|row| row.id.clone())
}

/// 恢复两个方向的滚动值。
fn restore_scroll((x, y): (f32, f32)) -> ScrollMemory {
    ScrollMemory { x: x.max(0.0), y: y.max(0.0), ..Default::default() }
}
