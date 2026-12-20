//! 会话级撤销/重做快照栈（永久删除、PDF 写回与远端同步不入栈）。

use litboard_model::WorkspaceSnapshot;
use std::collections::VecDeque;

/// 撤销历史项（变更前与变更后工作区快照对）。
#[derive(Debug, Clone)]
pub struct UndoEntry {
    /// 操作简述。
    pub label: String,
    /// 操作前工作区快照。
    pub before: WorkspaceSnapshot,
    /// 操作后工作区快照。
    pub after: WorkspaceSnapshot,
}

/// 有界会话级撤销/重做栈。
#[derive(Debug, Clone)]
pub struct UndoStack {
    capacity: usize,
    undo: VecDeque<UndoEntry>,
    redo: Vec<UndoEntry>,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::with_capacity(50)
    }
}

impl UndoStack {
    /// 创建指定容量的撤销栈。
    pub fn with_capacity(capacity: usize) -> Self {
        Self { capacity: capacity.max(1), undo: VecDeque::new(), redo: Vec::new() }
    }

    /// 推入一条可撤销快照对并清空重做栈。
    pub fn push(&mut self, label: impl Into<String>, before: WorkspaceSnapshot, after: WorkspaceSnapshot) {
        if self.undo.len() >= self.capacity {
            self.undo.pop_front();
        }
        self.undo.push_back(UndoEntry { label: label.into(), before, after });
        self.redo.clear();
    }

    /// 撤销最近一次操作并返回应恢复的 `before` 快照。
    pub fn undo(&mut self) -> Option<WorkspaceSnapshot> {
        let entry = self.undo.pop_back()?;
        let restored = entry.before.clone();
        self.redo.push(entry);
        Some(restored)
    }

    /// 重做最近撤销的操作并返回 `after` 快照。
    pub fn redo(&mut self) -> Option<WorkspaceSnapshot> {
        let entry = self.redo.pop()?;
        let restored = entry.after.clone();
        self.undo.push_back(entry);
        Some(restored)
    }

    /// 返回当前可撤销步数。
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// 返回当前可重做步数。
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}
