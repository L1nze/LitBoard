//! 一个同步数据库动作的多个实体补丁合并为一次历史记录。

use super::{Patch, Rows, WorkspaceService};
use std::collections::HashSet;

impl Patch {
    /// 按发生顺序积累旧值，首次旧值即动作执行前的版本。
    pub(super) fn append(&mut self, next: Self) {
        self.papers.extend(next.papers);
        self.notes.extend(next.notes);
        self.folders.extend(next.folders);
        self.searches.extend(next.searches);
        self.colors.extend(next.colors);
    }

    /// 将分组补丁收敛为各实体首次变更前的版本。
    fn first_versions(&mut self) {
        retain_first(&mut self.papers);
        retain_first(&mut self.notes);
        retain_first(&mut self.folders);
        retain_first(&mut self.searches);
        retain_first(&mut self.colors);
    }

    /// 检查分组历史补丁的各类实体变更是否均为空。
    fn is_empty(&self) -> bool {
        self.papers.is_empty()
            && self.notes.is_empty()
            && self.folders.is_empty()
            && self.searches.is_empty()
            && self.colors.is_empty()
    }
}

/// 按主键保留每个实体首次记录的旧版本。
fn retain_first<T>(rows: &mut Rows<T>) {
    let mut seen = HashSet::new();
    rows.retain(|(id, _)| seen.insert(id.clone()));
}

impl WorkspaceService {
    /// 开始单个同步、纯数据库动作。调用方必须在动作结束时关闭分组。
    pub fn begin_history_group(&mut self) {
        assert!(self.history_group.is_none(), "history groups cannot nest");
        self.history_group = Some(Patch::default());
    }

    /// 将本动作涉及的全部实体记录为一个撤销项，空动作不改变历史。
    pub fn finish_history_group(&mut self, label: &str) {
        let mut group = self
            .history_group
            .take()
            .expect("history group not started");
        if group.is_empty() {
            return;
        }
        group.first_versions();
        group.record(label, self);
    }

    /// 回滚失败事务对内存实体的暂存改动。
    pub(crate) fn rollback_history_group(&mut self) {
        let mut group = self.history_group.take().expect("history group not started");
        group.first_versions();
        group.apply(&mut self.workspace, &mut self.dirty);
    }
}
