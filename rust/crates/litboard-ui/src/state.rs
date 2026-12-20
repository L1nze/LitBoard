//! 纯 UI 状态投影与用户动作定义（零数据库、网络与文件系统依赖）。

use crate::theme::{UiAppearance, UiLanguage};
use cpui::Sort;
use litboard_types::PaperId;
use std::collections::BTreeSet;

/// 左侧顶层文献范围筛选。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryScope {
    /// 全部有效文献。
    #[default]
    All,
    /// 未读文献。
    Unread,
    /// 在读文献。
    Reading,
}

/// 文件夹树节点投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderItemView {
    /// 目录标识。
    pub id: String,
    /// 目录名称。
    pub name: String,
    /// 父目录标识（根为空串）。
    pub parent_id: String,
    /// 目录下文献数。
    pub count: usize,
}

/// 文献表行与详情抽屉共用的文献投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperRowView {
    /// 文献标识。
    pub id: PaperId,
    /// 引用键。
    pub citekey: String,
    /// 标题。
    pub title: String,
    /// 作者摘要串。
    pub authors: String,
    /// 出版年份。
    pub year: Option<i64>,
    /// 期刊或会议名。
    pub venue: String,
    /// 阅读状态（`unread` / `reading`）。
    pub status: String,
    /// DOI。
    pub doi: String,
    /// 摘要文本。
    pub abstract_text: String,
    /// 标签列表。
    pub tags: Vec<String>,
    /// 所属目录列表。
    pub folder_ids: Vec<String>,
}

/// 界面发出的纯意图动作，由 `litboard-app` 统一分发执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiAction {
    /// 切换顶层筛选范围。
    SelectScope(LibraryScope),
    /// 选中目录树节点。
    SelectFolder(Option<String>),
    /// 选中表格中的某篇文献。
    SelectPaper(Option<PaperId>),
    /// 切换右侧详情抽屉显隐。
    ToggleDetailDrawer(bool),
    /// 搜索词更新。
    SearchChanged(String),
    /// 切换外观主题。
    SetAppearance(UiAppearance),
    /// 切换界面语言。
    SetLanguage(UiLanguage),
    /// 请求打开原生导入文件对话框。
    RequestImportDialog,
    /// 复制当前文献引用键到剪贴板。
    CopyCitation(String),
    /// 请求打开设置弹窗。
    OpenSettings,
    /// 关闭设置弹窗。
    CloseSettings,
    /// 触发更新检查入口。
    CheckUpdates,
    /// 确认删除指定文献。
    ConfirmDeletePaper(PaperId),
    /// 放弃未保存修改并退出。
    ConfirmQuit,
    /// 取消退出确认。
    CancelQuit,
}

/// 主界面持有的纯视图投影状态。
#[derive(Debug, Clone)]
pub struct UiViewState {
    /// 当前筛选范围。
    pub scope: LibraryScope,
    /// 当前选中目录。
    pub selected_folder: Option<String>,
    /// 展开的目录集合。
    pub expanded_folders: BTreeSet<String>,
    /// 目录列表。
    pub folders: Vec<FolderItemView>,
    /// 当前可见（筛选并排序后）的文献行。
    pub visible_papers: Vec<PaperRowView>,
    /// 当前选中行下标。
    pub selected_row: Option<usize>,
    /// 当前表格排序状态。
    pub table_sort: Option<Sort>,
    /// 顶部搜索输入文本。
    pub search_query: String,
    /// 顶部搜索框当前是否持有输入焦点。
    pub search_focused: bool,
    /// 是否打开详情抽屉。
    pub detail_drawer_open: bool,
    /// 是否打开设置弹窗。
    pub settings_open: bool,
    /// 是否打开退出确认弹窗。
    pub close_confirm_open: bool,
    /// 当前外观主题。
    pub appearance: UiAppearance,
    /// 当前界面语言。
    pub language: UiLanguage,
    /// 凭据后端名称展示。
    pub credential_backend: String,
    /// 更新状态文案展示。
    pub update_status_text: String,
    /// 顶部深链或状态提示条。
    pub status_banner: Option<String>,
    /// 是否存在未保存变更。
    pub dirty: bool,
}

impl UiViewState {
    /// 返回当前选中的文献投影。
    pub fn selected_paper(&self) -> Option<&PaperRowView> {
        self.selected_row.and_then(|idx| self.visible_papers.get(idx))
    }
}
