//! 纯 UI 状态投影根结构与用户意图动作枚举（零数据库、网络与文件系统依赖）。

use crate::governance_types::GovernanceState;
use crate::graph_types::CitationGraphViewState;
use crate::integration_state::IntegrationViewState;
pub use crate::paper_row::PaperRowView;
use crate::settings_actions::SyncDialogsState;
use crate::settings_state::SettingsViewState;
pub use crate::state_actions::UiAction;
use crate::state_types::{
    AddPaperDraft, AgentPanelState, CitationStyle, EditPaperDraft, EntityHitView, ExportFormat,
    FolderItemView, LibraryScope, LibraryStatsView, PaperNoteView, ReaderTabView, ResultViewMode,
    RightPanelTab, StatusFilter, TagSummaryView,
};
use crate::theme::{ThemePreset, UiAppearance, UiLanguage};
use cpui::Sort;
use litboard_types::PaperId;
#[path = "paper_table_sort.rs"]
pub(crate) mod table_sort;
pub use table_sort::ExtraTableColumn;
#[path = "table_preferences.rs"]
pub mod table_preferences;
use std::collections::{BTreeMap, BTreeSet};

/// 阅读器右侧工作台交互草稿状态（行内评论编辑、批注标签、多选批注、内嵌笔记、大纲缩略图与 EPUB 状态）。
#[derive(Debug, Clone, Default)]
pub struct ReaderWorkbenchState {
    /// 离线快照标题、只读正文分页和当前页。
    pub snapshot_preview: Option<(String, Vec<String>, usize)>,
    /// `/` 快捷键触发的单次聚焦搜索框标记（避免失焦后反复抢焦）。
    pub focus_search_requested: bool,
    /// 当前是否处于 `F11` 全屏状态。
    pub window_fullscreen: bool,
    /// 左侧阅读器导航分页（页面缩略图 / 文档大纲）。
    pub sidebar_tab: crate::reader_sidebar::ReaderSidebarTab,
    /// 按标签 ID 缓存的结构化可点击 PDF 大纲条目。
    pub sidebar_outline: BTreeMap<String, Vec<crate::reader_sidebar::OutlineNodeView>>,
    /// 按标签 ID 缓存的 PDF 页面缩略图列表。
    pub sidebar_thumbs: BTreeMap<String, Vec<crate::reader_sidebar::PageThumbView>>,
    /// 增强型文内查找栏状态（`Aa` / `W` / 命中游标）。
    pub find_state: crate::reader_sidebar::ReaderFindState,
    /// 按标签 ID 挂载的独立 EPUB 阅读视图状态。
    pub epub_views: BTreeMap<String, crate::epub_reader::EpubReaderViewState>,
    /// 文献详情原地添加标签草稿。
    pub detail_tag_input: String,
    /// 文献详情原地阅读笔记草稿对应的文献 ID。
    pub detail_notes_paper_id: Option<PaperId>,
    /// 文献详情原地阅读笔记编辑草稿。
    pub detail_notes_draft: String,
    /// 详情编辑时对应的首条笔记 ID。
    pub detail_note_id: Option<String>,
    /// 详情草稿的已知正文基线。
    pub detail_notes_base: String,
    /// 详情笔记保存失败，等待重试。
    pub detail_notes_failed: bool,
    /// 完整编辑表单的笔记目标和正文基线。
    pub edit_notes_base: Option<(Option<String>, String)>,
    /// 完整表单笔记尚未成功提交。
    pub edit_notes_failed: bool,
    /// 上次笔记输入时间，用于防抖。
    pub note_input_at: Option<std::time::Instant>,
    /// 右侧面板行内输入框当前是否持有键盘焦点（阻断单键快捷键误触发）。
    pub inline_text_focused: bool,
    /// 正在行内编辑评论的批注 ID。
    pub editing_comment_id: Option<String>,
    /// 行内评论编辑草稿。
    pub editing_comment_draft: String,
    /// 打开评论编辑时的原文。
    pub editing_comment_base: String,
    /// 正在输入新标签的批注 ID。
    pub tag_input_id: Option<String>,
    /// 新增批注标签输入草稿。
    pub tag_input_draft: String,
    /// 勾选待批量加入笔记的批注 ID 集合。
    pub selected_annotation_ids: BTreeSet<String>,
    /// 内嵌笔记面板当前选中的笔记 ID。
    pub active_note_id: Option<String>,
    /// 内嵌笔记正文编辑草稿。
    pub note_draft_content: String,
    /// 内嵌笔记草稿的已知正文基线。
    pub note_draft_base: String,
    /// 内嵌笔记保存失败，等待重试。
    pub note_draft_failed: bool,
    /// 活动阅读标签对应的笔记投影。
    pub reader_notes: Vec<PaperNoteView>,
    /// 内嵌笔记是否处于 Markdown 预览模式（否则为编辑态）。
    pub note_preview_mode: bool,
    /// 是否展开新建笔记标题输入行。
    pub note_new_open: bool,
    /// 新建笔记标题草稿。
    pub note_new_title: String,
}

impl ReaderWorkbenchState {
    /// 记录评论原文并开始编辑。
    pub fn begin_comment_edit(&mut self, id: &str, comment: &str) {
        self.editing_comment_id = Some(id.into());
        self.editing_comment_draft = comment.into();
        self.editing_comment_base.clone_from(&self.editing_comment_draft);
    }

    /// 检查评论输入是否变动。
    pub fn comment_draft_changed(&self) -> bool {
        self.editing_comment_id.is_some() && self.editing_comment_draft != self.editing_comment_base
    }

    /// 结束评论编辑并清理临时文本。
    pub fn clear_comment_draft(&mut self) {
        self.editing_comment_id = None;
        self.editing_comment_draft.clear();
        self.editing_comment_base.clear();
    }
}

/// 主界面持有的纯视图投影状态。
#[derive(Debug, Clone, Default)]
pub struct UiViewState {
    #[doc = "左侧顶层文献范围。"] pub scope: LibraryScope,
    #[doc = "中间阅读状态分段筛选。"] pub status_filter: StatusFilter,
    #[doc = "中间结果视图模式。"] pub result_view: ResultViewMode,
    #[doc = "当前主要添加目标目录。"] pub selected_folder: Option<String>,
    #[doc = "多选目录节点（空集合表示普通单选）。"] pub selected_folders: BTreeSet<String>,
    #[doc = "多选加入顺序，用于主目录切换。"] pub folder_selection_order: Vec<String>,
    #[doc = "目录范围选择锚点。"] pub folder_selection_anchor: Option<String>,
    #[doc = "目录树是否持有选择焦点。"] pub folder_has_focus: bool,
    #[doc = "焦点行独立于多选主目录。"] pub folder_focus_id: Option<String>,
    #[doc = "当前激活标签筛选。"] pub selected_tag: Option<String>,
    #[doc = "当前激活年份柱子筛选。"] pub selected_year: Option<i64>,
    #[doc = "是否开启全文检索。"] pub fulltext_enabled: bool,
    #[doc = "当前高级检索语法错误。"] pub search_error: Option<String>,
    #[doc = "全文检索状态提示。"] pub fulltext_status: String,
    #[doc = "展开的目录集合。"] pub expanded_folders: BTreeSet<String>,
    #[doc = "表格中展开附件子行的文献 ID 集合。"] pub expanded_paper_ids: BTreeSet<PaperId>,
    #[doc = "按批注 ID 索引的批注标签映射（由后端投影实时同步）。"] pub annotation_tags: BTreeMap<String, Vec<String>>,
    #[doc = "按批注 ID 索引的 1 基页码映射（供批注点击跳页）。"] pub annotation_pages: BTreeMap<String, usize>,
    #[doc = "阅读器右侧工作台交互草稿与内嵌笔记状态。"] pub reader_workbench: ReaderWorkbenchState,
    #[doc = "目录列表。"] pub folders: Vec<FolderItemView>,
    #[doc = "常用标签汇总。"] pub tags: Vec<TagSummaryView>,
    #[doc = "统计仪表盘数据。"] pub stats: LibraryStatsView,
    #[doc = "当前可见文献行。"] pub visible_papers: Vec<PaperRowView>,
    #[doc = "批注/笔记/附件/全文命中列表。"] pub entity_hits: Vec<EntityHitView>,
    #[doc = "当前选中文献的关联独立笔记。"] pub selected_paper_notes: Vec<PaperNoteView>,
    #[doc = "焦点另属一篇文献时的首条有效笔记。"] pub focused_primary_note: Option<PaperNoteView>,
    #[doc = "当前选中行下标。"] pub selected_row: Option<usize>,
    #[doc = "恢复后等待定位的文献 ID。"] pub library_selected_id: Option<PaperId>,
    #[doc = "目录标签没有点选文献时保留空选中。"] pub library_allow_empty_selection: bool,
    #[doc = "文献行范围选择锚点（稳定文献 ID）。"] pub paper_selection_anchor: Option<PaperId>,
    #[doc = "用户选择的固定列排序。"] pub table_sort: Option<Sort>,
    #[doc = "文献表宽度和普通列显隐。"] pub column_layout: table_preferences::ColumnLayout,
    #[doc = "当前检索中是否由表头排序优先。"] pub search_sort_override: bool,
    #[doc = "当前文献列表是否按检索相关度优先。"] pub search_relevance_order: bool,
    #[doc = "顶部搜索输入文本。"] pub search_query: String,
    #[doc = "专用弹窗提交的完整小写引用键。"] pub exact_bibkeys: BTreeSet<String>,
    #[doc = "搜索框当前是否持有输入焦点。"] pub search_focused: bool,
    #[doc = "是否收起左侧导航栏。"] pub left_sidebar_collapsed: bool,
    #[doc = "左侧导航栏可拖拽宽度（像素）。"] pub left_sidebar_width: f32,
    #[doc = "是否收起底部常用标签区。"] pub tags_collapsed: bool,
    #[doc = "是否显示新建文件夹表单。"] pub new_folder_open: bool,
    #[doc = "新建文件夹名称草稿。"] pub new_folder_name: String,
    #[doc = "是否收起顶部统计面板。"] pub stats_collapsed: bool,
    #[doc = "年份柱状图是否查看全部年份（否则近十年）。"] pub chart_all_years: bool,
    #[doc = "是否收起右侧常驻多面板。"] pub right_sidebar_collapsed: bool,
    #[doc = "当前窗口已折叠的论文详情分组。"] pub collapsed_detail_sections: std::collections::BTreeSet<String>,
    #[doc = "右侧多面板可拖拽宽度（像素）。"] pub right_sidebar_width: f32,
    #[doc = "当前右侧常驻面板。"] pub right_panel: RightPanelTab,
    #[doc = "是否处于右侧详情行内编辑态。"] pub detail_editing: bool,
    #[doc = "文献表单上次保存的输入。"] pub paper_edit_base: Option<EditPaperDraft>,
    #[doc = "编辑开始或上次保存的题录投影。"] pub paper_edit_source: Option<EditPaperDraft>,
    #[doc = "等待自动保存的最近表单输入时间。"] pub paper_edit_input_at: Option<std::time::Instant>,
    #[doc = "右侧详情阅读笔记是否处于预览态。"] pub notes_preview_mode: bool,
    #[doc = "右侧详情行内编辑草稿。"] pub edit_draft: EditPaperDraft,
    #[doc = "批注与笔记面板的新建笔记标题草稿。"] pub new_note_title: String,
    #[doc = "批注与笔记面板的新建笔记正文草稿。"] pub new_note_content: String,
    #[doc = "新建关联笔记的原文献归属。"] pub new_note_paper_id: Option<PaperId>,
    #[doc = "新建关联笔记第一次提交所用的 ID。"] pub new_note_pending_id: Option<String>,
    #[doc = "已打开的阅读标签页集合。"] pub reader_tabs: Vec<ReaderTabView>,
    #[doc = "工作区窗格、标签和当前焦点。"] pub workspace: crate::WorkspaceTabs,
    #[doc = "各库标签的独立视图缓存。"] pub library_tabs: crate::LibraryTabs,
    #[doc = "当前库列表是否需要重新投影。"] pub library_stale: bool,
    #[doc = "当前库列表视图的重置版本。"] pub library_view_version: u64,
    #[doc = "当前库的列表滚动位置。"] pub library_scroll: crate::LibraryScroll,
    #[doc = "当前阅读文献的详情。"] pub reader_paper: Option<PaperRowView>,
    #[doc = "读者标签的自定义名称。"] pub workspace_reader_labels: BTreeMap<String, String>,
    #[doc = "可接收标签的其他窗口。"] pub workspace_windows: Vec<(u64, String)>,
    #[doc = "本窗口的进程内工作区标识。"] pub workspace_window_id: u64,
    #[doc = "有可重新打开的工作区窗口。"] pub workspace_has_closed_window: bool,
    #[doc = "退出确认面向全部应用窗口。"] pub workspace_quit_all: bool,
    #[doc = "此窗口独立打开的笔记和草稿。"] pub workspace_notes: BTreeMap<String, crate::WorkspaceNoteView>,
    #[doc = "当前激活标签页（`None` 为文献库主视图）。"] pub active_tab_id: Option<String>,
    #[doc = "AI 助手面板状态。"] pub agent: AgentPanelState,
    #[doc = "纯 Rust 引文网络三栏视图状态。"] pub graph_view: CitationGraphViewState,
    #[doc = "是否可撤销。"] pub can_undo: bool,
    #[doc = "是否可重做。"] pub can_redo: bool,
    #[doc = "同步状态文案。"] pub sync_status: String,
    #[doc = "是否打开快速详情抽屉。"] pub detail_drawer_open: bool,
    #[doc = "是否打开设置弹窗。"] pub settings_open: bool,
    #[doc = "是否打开添加文献弹窗。"] pub add_dialog_open: bool,
    #[doc = "添加文献表单草稿。"] pub add_draft: AddPaperDraft,
    #[doc = "是否打开引用生成弹窗。"] pub cite_dialog_open: bool,
    #[doc = "预渲染的四类引用结果 `(标签, 样式, 文本)`。"] pub citation_previews: Vec<(String, CitationStyle, String)>,
    #[doc = "是否打开导出弹窗。"] pub export_dialog_open: bool,
    #[doc = "当前选中导出格式。"] pub export_format: ExportFormat,
    #[doc = "导出弹窗中的文献范围。"] pub export_target: crate::ExportTarget,
    #[doc = "导出内容实时预览。"] pub export_preview: String,
    #[doc = "是否打开粘贴 BibTeX 弹窗。"] pub paste_dialog_open: bool,
    #[doc = "粘贴 BibTeX 文本框内容。"] pub paste_bibtex_text: String,
    #[doc = "待确认的独立 JSON 整库恢复提示。"] pub restore_json_prompt: Option<crate::JsonRestorePrompt>,
    #[doc = "是否打开检索语法速查弹窗。"] pub search_help_open: bool,
    #[doc = "是否打开浏览器扩展状态弹窗。"] pub bridge_dialog_open: bool,
    #[doc = "是否打开退出确认弹窗。"] pub close_confirm_open: bool,
    #[doc = "是否等待确认放弃草稿并重载。"] pub reload_confirm_open: bool,
    #[doc = "已本地化的退出保存失败或演示数据提示。"] pub close_notice: Option<String>,
    #[doc = "当前策展主题预设。"] pub theme_preset: ThemePreset,
    #[doc = "当前外观主题。"] pub appearance: UiAppearance,
    #[doc = "当前界面语言。"] pub language: UiLanguage,
    #[doc = "凭据后端名称展示。"] pub credential_backend: String,
    #[doc = "当前应用语义版本标签（如 v2.0.0）。"] pub app_version: String,
    #[doc = "显示命令行演示模式及退出提示。"] pub demo_mode: bool,
    #[doc = "更新状态文案展示。"] pub update_status_text: String,
    #[doc = "顶部深链或状态提示条。"] pub status_banner: Option<String>,
    #[doc = "是否存在未保存变更。"] pub dirty: bool,
    #[doc = "4 分组设置中心视图状态。"] pub settings: SettingsViewState,
    #[doc = "云同步对照与冲突报告弹窗状态。"] pub sync_dialogs: SyncDialogsState,
    #[doc = "外部集成弹窗与后台任务投影状态。"] pub integrations: IntegrationViewState,
    #[doc = "文献库治理、多选批量操作、查询构建器、互链与通知中心子状态。"] pub gov: GovernanceState,
}
