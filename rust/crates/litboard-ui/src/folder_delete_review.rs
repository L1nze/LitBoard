//! 目录删除确认时冻结的选区、子树和显示名称。

use std::collections::BTreeSet;

/// 用户看到和确认的目录删除范围。
#[derive(Debug, Clone)]
pub struct FolderDeleteReview {
    /// 用户选中的目录。
    pub root_ids: BTreeSet<String>,
    /// 确认涉及的完整子树。
    pub target_ids: BTreeSet<String>,
    /// 选中目录的显示名称。
    pub names: Vec<String>,
}
