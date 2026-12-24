//! 有界撤销栈。文献库使用实体级补丁，保留快照调用兼容性。

use litboard_model::WorkspaceSnapshot;
use std::collections::VecDeque;

/// 一次编辑的正反向补丁。
#[derive(Debug, Clone)]
pub struct UndoEntry<T = WorkspaceSnapshot> {
    /// 操作简述。
    pub label: String,
    /// 撤销补丁。
    pub before: T,
    /// 重做补丁。
    pub after: T,
}

/// 有界会话级撤销与重做栈。
#[derive(Debug, Clone)]
pub struct UndoStack<T = WorkspaceSnapshot> {
    capacity: usize,
    undo: VecDeque<UndoEntry<T>>,
    redo: Vec<UndoEntry<T>>,
}

impl<T> Default for UndoStack<T> {
    /// 默认保留五十次操作。
    fn default() -> Self {
        Self::with_capacity(50)
    }
}

impl<T: Clone> UndoStack<T> {
    /// 返回撤销补丁副本。
    pub fn undo(&mut self) -> Option<T> {
        self.step(true).cloned()
    }

    /// 返回重做补丁副本。
    pub fn redo(&mut self) -> Option<T> {
        self.step(false).cloned()
    }
}

impl<T> UndoStack<T> {
    /// 创建指定容量的撤销栈。
    pub fn with_capacity(capacity: usize) -> Self {
        Self { capacity: capacity.max(1), undo: VecDeque::new(), redo: Vec::new() }
    }

    /// 推入一对补丁并清空重做栈。
    pub fn push(&mut self, label: impl Into<String>, before: T, after: T) {
        if self.undo.len() >= self.capacity { self.undo.pop_front(); }
        self.undo.push_back(UndoEntry { label: label.into(), before, after });
        self.redo.clear();
    }

    /// 移动历史游标并借用相应补丁。
    pub fn step(&mut self, undo: bool) -> Option<&T> {
        if undo {
            self.redo.push(self.undo.pop_back()?);
            Some(&self.redo.last()?.before)
        } else {
            self.undo.push_back(self.redo.pop()?);
            Some(&self.undo.back()?.after)
        }
    }

    /// 遍历撤销和重做记录，不移动历史游标。
    pub fn entries(&self) -> impl Iterator<Item = &UndoEntry<T>> {
        self.undo.iter().chain(self.redo.iter())
    }

    /// 保留满足谓词的撤销和重做记录，维持原有顺序。
    pub fn retain(&mut self, mut keep: impl FnMut(&UndoEntry<T>) -> bool) {
        self.undo.retain(&mut keep);
        self.redo.retain(keep);
    }

    /// 判断当前是否可撤销。
    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }

    /// 判断当前是否可重做。
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }
}
