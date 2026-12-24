//! 文献与目录多选及拖动的纯 UI 意图。

use super::FolderDropMode;
use litboard_types::PaperId;
use crate::state_types::LibraryScope;
use std::collections::BTreeSet;

/// 目录与文献表的选择和拖动操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionAction {
    /// Ctrl/Shift 目录选择。
    Folder {
        /// 目标目录。
        id: String,
        /// Ctrl 加入或切换。
        additive: bool,
        /// Shift 区间。
        range: bool,
    },
    /// 表格主行点击，更新勾选与范围锚点。
    Paper {
        /// 目标文献。
        id: PaperId,
        /// Ctrl 加入或切换。
        additive: bool,
        /// Shift 区间。
        range: bool,
    },
    /// 拖动多个目录为连续块。
    MoveFolders {
        /// 冻结的源目录集合。
        source_ids: Vec<String>,
        /// 落点目录。
        target_id: Option<String>,
        /// 落点模式。
        mode: FolderDropMode,
    },
    /// 归档拖动文献，空目标表示未分类。
    DropPapersToFolder {
        /// 冻结的文献集合。
        ids: Vec<PaperId>,
        /// 目标目录。
        folder: String,
        /// Shift 移动的单一来源目录。
        remove_from: Option<String>,
    },
    /// 请求确认删除所选目录子树。
    RequestDeleteFolders(Vec<String>),
    /// 确认已预览的目录子树。
    DeleteFolders {
        /// 用户选中的根节点。
        roots: BTreeSet<String>,
        /// 确认时显示的全部节点。
        targets: BTreeSet<String>,
    },
    /// 选取本地目录，明确指定库内目标。
    ImportFolderInto(Option<String>),
    /// 请求确认操作全部可恢复文献。
    RequestTrashScope {
        /// 为真时清空，否则恢复全部。
        permanent: bool,
    },
    /// 在内置视图范围内打开引文图。
    OpenScopeGraph(LibraryScope),
    /// 将拖动文献送入软删除确认。
    RequestTrashPapers(Vec<PaperId>),
}
