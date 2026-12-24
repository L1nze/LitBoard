//! 保存和恢复仅含布局与标签身份的工作区。

use super::{NEXT_LIBRARY_ID, Pane, PaneTree, WorkspaceTab, WorkspaceTabs};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::Ordering;

/// 可持久化的窗格树、焦点和固定标签。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceLayoutSnapshot {
    root: PaneSnapshot,
    focused: u64,
    pinned: Vec<WorkspaceTab>,
    #[serde(default)]
    library_recent: Vec<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum PaneSnapshot {
    Pane { id: u64, tabs: Vec<WorkspaceTab>, active: usize },
    Split { id: u64, vertical: bool, ratio: f32, first: Box<Self>, second: Box<Self> },
}

impl WorkspaceLayoutSnapshot {
    /// 从旧版记录移除已弃用的隐式固定。
    pub fn remove_pin(&mut self, tab: &WorkspaceTab) {
        self.pinned.retain(|pinned| pinned != tab);
    }
}

impl WorkspaceTabs {
    /// 导出轻量布局。
    pub fn snapshot(&self) -> WorkspaceLayoutSnapshot {
        WorkspaceLayoutSnapshot {
            root: PaneSnapshot::capture(&self.root),
            focused: self.focused,
            pinned: self.all_tabs().into_iter().filter(|tab| self.is_pinned(tab)).collect(),
            library_recent: self.library_recent.clone(),
        }
    }

    /// 恢复布局并更新标签编号上界。
    pub fn restore(snapshot: WorkspaceLayoutSnapshot) -> Self {
        let mut registered = HashSet::new();
        let max = snapshot.root.max_id();
        let mut layout = Self {
            root: snapshot.root.restore(&mut registered),
            focused: snapshot.focused,
            next_id: max.saturating_add(1),
            library_recent: snapshot.library_recent,
            ..Self::default()
        };
        for tab in &registered {
            if let WorkspaceTab::Library(id) = tab {
                NEXT_LIBRARY_ID.fetch_max(id.saturating_add(1), Ordering::Relaxed);
            }
        }
        layout.library_recent.retain(|id| registered.contains(&WorkspaceTab::Library(*id)));
        for tab in snapshot.pinned { layout.set_pinned(&tab, true); }
        layout.compact();
        layout.remember_library();
        layout
    }
}

impl PaneSnapshot {
    /// 记录窗格与递归分隔比例。
    fn capture(tree: &PaneTree) -> Self {
        match tree {
            PaneTree::Pane(pane) => Self::Pane { id: pane.id, tabs: pane.tabs.clone(), active: pane.active },
            PaneTree::Split { id, vertical, ratio, first, second, .. } => Self::Split {
                id: *id, vertical: *vertical, ratio: *ratio,
                first: Box::new(Self::capture(first)), second: Box::new(Self::capture(second)),
            },
        }
    }

    /// 回放窗格并去除重复标签。
    fn restore(self, registered: &mut HashSet<WorkspaceTab>) -> PaneTree {
        match self {
            Self::Pane { id, mut tabs, active } => {
                tabs.retain(|tab| registered.insert(tab.clone()));
                let active = active.min(tabs.len().saturating_sub(1));
                PaneTree::Pane(Pane { id, tabs, active, size: (0.0, 0.0) })
            }
            Self::Split { id, vertical, ratio, first, second } => PaneTree::Split {
                id, vertical, ratio: ratio.clamp(0.1, 0.9), initial_extent: 0.0,
                first: Box::new(first.restore(registered)), second: Box::new(second.restore(registered)),
            },
        }
    }

    /// 返回最高窗格节点编号。
    fn max_id(&self) -> u64 {
        match self {
            Self::Pane { id, .. } => *id,
            Self::Split { id, first, second, .. } => (*id).max(first.max_id()).max(second.max_id()),
        }
    }
}
