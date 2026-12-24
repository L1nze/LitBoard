//! 固定标签、批量关闭与焦点循环。

use super::{PaneTree, WorkspaceTab, WorkspaceTabs};
use std::time::Instant;

impl WorkspaceTabs {
    /// 检查标签是否属于当前窗口。
    pub fn contains(&self, tab: &WorkspaceTab) -> bool {
        self.locate(tab).is_some()
    }

    /// 按窗格和标签的显示顺序列出标签。
    pub fn all_tabs(&self) -> Vec<WorkspaceTab> {
        let mut tabs = Vec::new();
        self.root.collect_tabs(&mut tabs);
        tabs
    }

    /// 返回指定标签所在窗格的相邻标签。
    pub fn siblings(&self, tab: &WorkspaceTab) -> (&[WorkspaceTab], usize) {
        let Some((id, index)) = self.locate(tab) else { return (&[], 0) };
        self.root.find(&|p| p.id == id).map_or((&[], 0), |p| (&p.tabs, index))
    }

    /// 返回是否已固定。
    pub fn is_pinned(&self, tab: &WorkspaceTab) -> bool {
        self.pinned.contains(tab)
    }

    /// 固定标签并将固定标签排在前面。
    pub fn set_pinned(&mut self, tab: &WorkspaceTab, pinned: bool) {
        let Some((id, index)) = self.locate(tab) else { return };
        if self.is_pinned(tab) == pinned { return; }
        if pinned { self.pinned.insert(tab.clone()); } else { self.pinned.remove(tab); }
        let active = self.pane_mut(id).active().cloned();
        let tab = self.pane_mut(id).remove(index);
        let fixed_end = self.insertion_index(id, &tab, if pinned { usize::MAX } else { 0 });
        let pane = self.pane_mut(id);
        pane.tabs.insert(fixed_end, tab);
        pane.active = active.and_then(|tab| pane.tabs.iter().position(|item| item == &tab)).unwrap_or(0);
    }

    /// 约束插入位置，保持固定标签在先。
    pub(super) fn insertion_index(&self, id: u64, tab: &WorkspaceTab, index: usize) -> usize {
        let Some(pane) = self.root.find(&|p| p.id == id) else { return 0 };
        let end = pane.tabs.iter().take_while(|tab| self.is_pinned(tab)).count();
        if self.is_pinned(tab) { index.min(end) } else { index.clamp(end, pane.tabs.len()) }
    }

    /// 返回循环切换的目标标签。
    pub fn cycle_target(&self, step: i32) -> Option<WorkspaceTab> {
        let tabs = self.focused_tabs();
        let count = i64::try_from(tabs.len()).ok().filter(|count| *count > 0)?;
        let index = (self.focused_index() as i64 + i64::from(step)).rem_euclid(count) as usize;
        tabs.get(index).cloned()
    }

    /// 当前窗口是否有可恢复的标签。
    pub fn can_reopen(&self) -> bool {
        self.last_closed_at.is_some()
    }

    /// 返回最近关闭标签的时间。
    pub fn last_closed_at(&self) -> Option<Instant> {
        self.last_closed_at
    }

    /// 同步关闭记录的时间。
    pub(crate) fn set_last_closed_at(&mut self, time: Option<Instant>) {
        self.last_closed_at = time;
    }
}

impl PaneTree {
    /// 收集整棵窗格树的标签。
    pub(super) fn collect_tabs(&self, tabs: &mut Vec<WorkspaceTab>) {
        match self {
            Self::Pane(pane) => tabs.extend(pane.tabs.iter().cloned()),
            Self::Split { first, second, .. } => {
                first.collect_tabs(tabs);
                second.collect_tabs(tabs);
            }
        }
    }
}
