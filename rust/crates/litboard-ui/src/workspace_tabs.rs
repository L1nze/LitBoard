//! 管理窗格树、标签顺序及焦点。

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "workspace_snapshot.rs"]
mod snapshot;
pub use snapshot::WorkspaceLayoutSnapshot;
#[path = "workspace_tab_management.rs"]
mod management;
#[path = "workspace_pane_tree.rs"]
mod pane_tree;

static NEXT_LIBRARY_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
/// 工作区标签的稳定标识。
pub enum WorkspaceTab {
    /// 文献库浏览标签。
    Library(u64),
    /// PDF 或 EPUB 附件标签。
    Reader(String),
    /// 独立于阅读器的文献或主题笔记。
    Note {
        #[doc = "所属文献，主题笔记为空。"] paper_id: Option<litboard_types::PaperId>,
        #[doc = "笔记的稳定标识。"] note_id: String,
    },
}

/// 栏内插入或在窗格边缘拆分。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabDrop {
    /// 插入指定下标，使用移动前的顺序。
    Insert(usize),
    /// 在左侧拆分。
    Left,
    /// 在右侧拆分。
    Right,
    /// 在上方拆分。
    Top,
    /// 在下方拆分。
    Bottom,
}

#[derive(Debug, Clone)]
pub(crate) enum PaneTree {
    Pane(Pane),
    Split { id: u64, vertical: bool, ratio: f32, initial_extent: f32, first: Box<Self>, second: Box<Self> },
}

#[derive(Debug, Clone)]
pub(crate) struct Pane {
    pub(crate) id: u64,
    pub(crate) tabs: Vec<WorkspaceTab>,
    pub(crate) active: usize,
    pub(crate) size: (f32, f32),
}

impl Pane {
    /// 返回窗格内当前标签。
    pub(crate) fn active(&self) -> Option<&WorkspaceTab> {
        self.tabs.get(self.active)
    }

    /// 移除标签并保留相邻标签。
    fn remove(&mut self, index: usize) -> WorkspaceTab {
        let tab = self.tabs.remove(index);
        self.active -= usize::from(index < self.active);
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        tab
    }
}

/// 保存工作区布局及库标签使用顺序。
#[derive(Debug, Clone)]
pub struct WorkspaceTabs {
    pub(crate) root: PaneTree,
    pub(crate) focused: u64,
    next_id: u64,
    library_recent: Vec<u64>,
    pinned: HashSet<WorkspaceTab>,
    last_closed_at: Option<std::time::Instant>,
}

impl Default for WorkspaceTabs {
    /// 创建还未打开标签的单个窗格。
    fn default() -> Self {
        Self { root: PaneTree::Pane(Pane { id: 0, tabs: Vec::new(), active: 0, size: (0.0, 0.0) }),
            focused: 0, next_id: 1, library_recent: Vec::new(), pinned: HashSet::new(), last_closed_at: None }
    }
}

impl WorkspaceTabs {
    /// 当前窗格的标签列表。
    pub fn focused_tabs(&self) -> &[WorkspaceTab] {
        self.root.find(&|p| p.id == self.focused).map_or(&[], |p| &p.tabs)
    }

    /// 当前窗格的选中下标。
    pub fn focused_index(&self) -> usize {
        self.root.find(&|p| p.id == self.focused).map_or(0, |p| p.active)
    }

    /// 返回具有焦点的标签。
    pub fn active(&self) -> Option<&WorkspaceTab> {
        self.focused_tabs().get(self.focused_index())
    }

    /// 返回当前显示的全部库标签。
    pub fn visible_libraries(&self) -> Vec<u64> {
        let mut ids = Vec::new();
        self.root.visible_libraries(&mut ids);
        ids
    }

    /// 优先复用当前或最近使用的库标签。
    pub fn recent_library(&self) -> Option<u64> {
        if let Some(WorkspaceTab::Library(id)) = self.active() { return Some(*id); }
        self.library_recent.first().copied()
    }

    /// 检查库标签是否位于另一窗格。
    pub fn library_in_other_pane(&self, id: u64) -> bool {
        self.locate(&WorkspaceTab::Library(id)).is_some_and(|(pane, _)| pane != self.focused)
    }

    /// 显示另一窗格中的标签并保留焦点。
    pub fn reveal(&mut self, tab: &WorkspaceTab) {
        let focused = self.focused;
        self.select(tab);
        self.focused = focused;
    }

    /// 给新节点分配稳定编号。
    fn allocate(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// 在当前窗格打开新库标签。
    pub fn add_library(&mut self) -> u64 {
        let id = NEXT_LIBRARY_ID.fetch_add(1, Ordering::Relaxed);
        self.open(WorkspaceTab::Library(id));
        id
    }

    /// 激活已有标签或将新标签插入当前窗格。
    pub fn open(&mut self, tab: WorkspaceTab) {
        if self.select(&tab) { return; }
        let pane = self.pane_mut(self.focused);
        pane.tabs.push(tab);
        pane.active = pane.tabs.len() - 1;
        self.remember_library();
    }

    /// 激活已有标签并切换窗格焦点。
    pub fn select(&mut self, tab: &WorkspaceTab) -> bool {
        let Some((id, index)) = self.locate(tab) else { return false };
        self.pane_mut(id).active = index;
        self.focused = id;
        self.remember_library();
        true
    }

    /// 更新最近使用的库标签。
    fn remember_library(&mut self) {
        let Some(WorkspaceTab::Library(id)) = self.active().cloned() else { return };
        self.library_recent.retain(|x| *x != id);
        self.library_recent.insert(0, id);
    }

    /// 查找标签原来的窗格与下标。
    pub(crate) fn locate(&self, tab: &WorkspaceTab) -> Option<(u64, usize)> {
        let pane = self.root.find(&|p| p.tabs.contains(tab))?;
        Some((pane.id, pane.tabs.iter().position(|t| t == tab)?))
    }

    /// 获取已知存在的窗格。
    fn pane_mut(&mut self, id: u64) -> &mut Pane {
        let Some(PaneTree::Pane(pane)) = self.root.node_mut(id) else { unreachable!() };
        pane
    }

    /// 记录窗格尺寸供新分栏等分。
    pub(crate) fn remember_size(&mut self, id: u64, size: (f32, f32)) {
        if size.0 > 0.0 && size.1 > 0.0
            && let Some(PaneTree::Pane(pane)) = self.root.node_mut(id)
        {
            pane.size = size;
        }
    }

    /// 关闭标签并收起空窗格。
    pub fn close(&mut self, tab: &WorkspaceTab) {
        let Some((id, index)) = self.locate(tab) else { return };
        self.pane_mut(id).remove(index);
        self.pinned.remove(tab);
        if let WorkspaceTab::Library(id) = tab { self.library_recent.retain(|x| x != id); }
        self.compact();
        self.remember_library();
    }

    /// 空树恢复为单个空窗格。
    fn compact(&mut self) {
        let empty = PaneTree::Pane(Pane { id: self.focused, tabs: Vec::new(), active: 0, size: (0.0, 0.0) });
        let root = std::mem::replace(&mut self.root, empty.clone());
        self.root = root.compact().unwrap_or(empty);
        if self.root.find(&|p| p.id == self.focused).is_none() {
            self.focused = self.root.find(&|_| true).expect("存在窗格").id;
        }
    }

    /// 检查落区是否有效。
    pub(crate) fn can_drop(&self, tab: &WorkspaceTab, target: u64, drop: TabDrop) -> bool {
        let Some((source, _)) = self.locate(tab) else { return false };
        let Some(pane) = self.root.find(&|p| p.id == target) else { return false };
        matches!(drop, TabDrop::Insert(_)) || source != target || pane.tabs.len() > 1
    }

    /// 提交移动，随后压缩空窗格。
    pub fn move_tab(&mut self, tab: &WorkspaceTab, target: u64, drop: TabDrop) {
        if !self.can_drop(tab, target, drop) { return; }
        let Some((source, old_index)) = self.locate(tab) else { return };
        let tab = self.pane_mut(source).remove(old_index);
        match drop {
            TabDrop::Insert(index) => {
                let index = index.saturating_sub(usize::from(source == target && old_index < index));
                let index = self.insertion_index(target, &tab, index);
                let pane = self.pane_mut(target);
                pane.tabs.insert(index, tab);
                pane.active = index;
                self.focused = target;
            }
            _ => self.split(target, tab, drop),
        }
        self.compact();
        self.remember_library();
    }

    /// 将目标窗格替换为等分节点。
    fn split(&mut self, target: u64, tab: WorkspaceTab, drop: TabDrop) {
        let id = self.allocate();
        let new_id = self.allocate();
        let (w, h) = self.pane_mut(target).size;
        let vertical = matches!(drop, TabDrop::Top | TabDrop::Bottom);
        let initial_extent = if vertical { h } else { w };
        let new_pane = PaneTree::Pane(Pane { id: new_id, tabs: vec![tab], active: 0, size: (0.0, 0.0) });
        let node = self.root.node_mut(target).expect("存在目标窗格");
        let old_pane = std::mem::replace(node, new_pane.clone());
        let (first, second) = if matches!(drop, TabDrop::Left | TabDrop::Top) {
            (new_pane, old_pane)
        } else {
            (old_pane, new_pane)
        };
        *node = PaneTree::Split { id, ratio: 0.5, vertical, initial_extent,
            first: Box::new(first), second: Box::new(second) };
        self.focused = new_id;
    }
}
