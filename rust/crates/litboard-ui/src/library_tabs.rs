//! 按标签保存库检索、目录、选择、排序与滚动。

use crate::{EntityHitView, LibraryScope, PaperRowView, ResultViewMode, StatusFilter, UiViewState};
use crate::governance_types::QueryCondRow;
use cpui::{Id, Response, Sort, Ui};
use litboard_types::PaperId;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Instant;

#[path = "library_tab_snapshot.rs"]
mod snapshot;
pub use snapshot::LibraryTabSnapshot;

/// 记录跨窗格移动前的滚动位置。
#[derive(Debug, Clone, Default)]
pub(crate) struct ScrollMemory {
    area: Option<Id>,
    pub(crate) y: f32,
    x: f32,
}

impl ScrollMemory {
    /// 恢复或读取列表的滚动量。
    pub(crate) fn sync(&mut self, ui: &mut Ui<'_>, area: &Response, horizontal: bool) -> bool {
        if self.area != Some(area.id()) || ui.scroll_metrics(area).is_none() {
            self.area = Some(area.id());
            ui.set_scroll_offset(area, self.y);
            if horizontal { ui.set_scroll_offset_x(area, self.x); }
            return true;
        }
        self.y = ui.scroll_offset(area);
        if horizontal { self.x = ui.scroll_offset_x(area); }
        false
    }
}

/// 表格与实体结果列表的滚动位置。
#[derive(Debug, Clone, Default)]
pub struct LibraryScroll {
    pub(crate) table: ScrollMemory,
    pub(crate) entities: ScrollMemory,
}

/// 文献库标签的目录或顶层范围。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryLocation {
    /// 具体目录。
    Folder(String),
    /// 顶层文献范围。
    Scope(LibraryScope),
}

/// 可跨窗挂接的库标签投影。
#[derive(Debug, Clone, Default)]
pub struct LibraryTabState {
    scope: LibraryScope,
    status_filter: StatusFilter,
    result_view: ResultViewMode,
    selected_folder: Option<String>,
    selected_folders: BTreeSet<String>,
    folder_selection_order: Vec<String>,
    folder_selection_anchor: Option<String>,
    folder_has_focus: bool,
    folder_focus_id: Option<String>,
    selected_tag: Option<String>,
    selected_year: Option<i64>,
    fulltext_enabled: bool,
    fulltext_status: String,
    search_error: Option<String>,
    expanded_paper_ids: BTreeSet<PaperId>,
    visible_papers: Vec<PaperRowView>,
    entity_hits: Vec<EntityHitView>,
    selected_row: Option<usize>,
    library_selected_id: Option<PaperId>,
    library_allow_empty_selection: bool,
    paper_selection_anchor: Option<PaperId>,
    table_sort: Option<Sort>,
    search_sort_override: bool,
    search_relevance_order: bool,
    search_query: String,
    exact_bibkeys: BTreeSet<String>,
    search_focused: bool,
    library_view_version: u64,
    library_scroll: LibraryScroll,
    checked_ids: BTreeSet<PaperId>,
    query_rows: Vec<QueryCondRow>,
    library_stale: bool,
}

/// 恢复已关闭的库标签或阅读附件。
#[derive(Debug, Clone)]
pub enum ClosedWorkspaceTab {
    /// 闭合前的库标签。
    Library {
        #[doc = "库标签 ID。"] id: u64,
        #[doc = "轻量库状态。"] state: Box<LibraryTabSnapshot>,
        #[doc = "此前是否固定。"] pinned: bool,
    },
    /// 闭合前的阅读附件。
    Reader {
        #[doc = "文献 ID。"] paper_id: PaperId,
        #[doc = "附件 ID。"] file_id: String,
        #[doc = "关闭时附件路径和指纹。"] identity: Option<(String, String)>,
        #[doc = "关闭时已访问文件的大小和修改时间。"] file_stamp: Option<(u64, std::time::SystemTime)>,
        #[doc = "此前是否固定。"] pinned: bool,
    },
    /// 按原身份恢复独立笔记标签。
    Note {
        #[doc = "笔记所属文献。"] paper_id: Option<PaperId>,
        #[doc = "关闭前的笔记 ID。"] note_id: String,
        #[doc = "此前是否固定。"] pinned: bool,
    },
}

/// 缓存未挂载的标签与最近关闭记录。
#[derive(Debug, Clone, Default)]
pub struct LibraryTabs {
    mounted: Option<u64>,
    views: BTreeMap<u64, LibraryTabState>,
    idle: LibraryTabState,
    closed: VecDeque<(Instant, ClosedWorkspaceTab)>,
}

impl UiViewState {
    /// 返回当前挂载的库标签。
    pub fn mounted_library(&self) -> Option<u64> {
        self.library_tabs.mounted
    }

    /// 对调投影字段，避免复制文献列表。
    pub fn mount_library(&mut self, target: Option<u64>) {
        if target == self.library_tabs.mounted { return; }
        let old = std::mem::replace(&mut self.library_tabs.mounted, target);
        let mut previous = LibraryTabState::default();
        self.swap_library(&mut previous);
        let mut next = if let Some(id) = target {
            self.library_tabs.views.remove(&id).unwrap_or_else(|| LibraryTabState {
                library_stale: true, ..Default::default()
            })
        } else {
            std::mem::take(&mut self.library_tabs.idle)
        };
        if let Some(id) = old { self.library_tabs.views.insert(id, previous); }
        else { self.library_tabs.idle = previous; }
        self.swap_library(&mut next);
    }

    /// 交换库字段并保留全窗状态。
    fn swap_library(&mut self, tab: &mut LibraryTabState) {
        macro_rules! swap {
            ($($field:ident),* $(,)?) => { $(std::mem::swap(&mut self.$field, &mut tab.$field);)* };
        }
        swap!(
            scope, status_filter, result_view, selected_folder, selected_folders, folder_selection_order,
            folder_selection_anchor, folder_has_focus, folder_focus_id, selected_tag,
            selected_year, fulltext_enabled, fulltext_status, search_error, expanded_paper_ids,
            visible_papers, entity_hits, selected_row, library_selected_id, library_allow_empty_selection, paper_selection_anchor,
            table_sort, search_sort_override, search_relevance_order, search_query, exact_bibkeys,
            search_focused, library_view_version, library_scroll, library_stale
        );
        std::mem::swap(&mut self.gov.checked_ids, &mut tab.checked_ids);
        std::mem::swap(&mut self.gov.query_rows, &mut tab.query_rows);
    }

    /// 返回标签的主要目录或顶层范围。
    pub fn library_location(&self, id: u64) -> LibraryLocation {
        let (scope, folder) = if self.library_tabs.mounted == Some(id) {
            (self.scope, &self.selected_folder)
        } else if let Some(view) = self.library_tabs.views.get(&id) {
            (view.scope, &view.selected_folder)
        } else {
            return LibraryLocation::Scope(LibraryScope::All);
        };
        folder.clone().map_or(LibraryLocation::Scope(scope), LibraryLocation::Folder)
    }

    /// 刷新共享库数据后失效未挂载投影。
    pub fn invalidate_other_libraries(&mut self) {
        self.library_tabs.idle.library_stale = true;
        for view in self.library_tabs.views.values_mut() { view.library_stale = true; }
    }

    /// 取出可挂接到其他窗口的完整视图。
    pub fn take_library_tab(&mut self, id: u64) -> Option<LibraryTabState> {
        if self.mounted_library() == Some(id) { self.mount_library(None); }
        self.library_tabs.views.remove(&id)
    }

    /// 接收另一窗口的库标签。
    pub fn receive_library_tab(&mut self, id: u64, mut view: LibraryTabState) {
        view.search_focused = false;
        view.folder_has_focus = false;
        view.library_stale = true;
        self.library_tabs.views.insert(id, view);
    }

    /// 记录近期可恢复的关闭操作。
    pub fn push_closed_workspace_tab(&mut self, tab: ClosedWorkspaceTab) {
        let time = Instant::now();
        self.library_tabs.closed.push_back((time, tab));
        if self.library_tabs.closed.len() > 20 { self.library_tabs.closed.pop_front(); }
        self.workspace.set_last_closed_at(Some(time));
    }

    /// 取出最近关闭的标签。
    pub fn pop_closed_workspace_tab(&mut self) -> Option<ClosedWorkspaceTab> {
        let (_, tab) = self.library_tabs.closed.pop_back()?;
        self.workspace.set_last_closed_at(self.library_tabs.closed.back().map(|(time, _)| *time));
        Some(tab)
    }
}
