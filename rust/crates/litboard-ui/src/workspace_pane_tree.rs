//! 搜索窗格、分隔比例与压缩空窗格。

use super::{Pane, PaneTree, WorkspaceTab};

impl PaneTree {
    /// 返回满足条件的首个窗格。
    pub(super) fn find(&self, predicate: &impl Fn(&Pane) -> bool) -> Option<&Pane> {
        match self {
            Self::Pane(pane) => predicate(pane).then_some(pane),
            Self::Split { first, second, .. } => first.find(predicate).or_else(|| second.find(predicate)),
        }
    }

    /// 返回指定窗格所在节点。
    pub(super) fn node_mut(&mut self, id: u64) -> Option<&mut Self> {
        match self {
            Self::Pane(pane) if pane.id == id => Some(self),
            Self::Pane(_) => None,
            Self::Split { first, second, .. } => first.node_mut(id).or_else(|| second.node_mut(id)),
        }
    }

    /// 更新指定分隔线的比例。
    pub(crate) fn set_ratio(&mut self, id: u64, value: f32) -> bool {
        match self {
            Self::Pane(_) => false,
            Self::Split { id: current, ratio, .. } if *current == id => {
                *ratio = value;
                true
            }
            Self::Split { first, second, .. } => first.set_ratio(id, value) || second.set_ratio(id, value),
        }
    }

    /// 移除空窗格并压缩其父节点。
    pub(super) fn compact(self) -> Option<Self> {
        match self {
            Self::Pane(ref pane) => (!pane.tabs.is_empty()).then_some(self),
            Self::Split { id, vertical, ratio, initial_extent, first, second } => match (first.compact(), second.compact()) {
                (Some(first), Some(second)) => Some(Self::Split {
                    id, vertical, ratio, initial_extent, first: Box::new(first), second: Box::new(second),
                }),
                (first, second) => first.or(second),
            },
        }
    }

    /// 收集各窗格当前显示的库标签。
    pub(super) fn visible_libraries(&self, ids: &mut Vec<u64>) {
        match self {
            Self::Pane(pane) => {
                if let Some(WorkspaceTab::Library(id)) = pane.active() { ids.push(*id); }
            }
            Self::Split { first, second, .. } => {
                first.visible_libraries(ids);
                second.visible_libraries(ids);
            }
        }
    }
}
