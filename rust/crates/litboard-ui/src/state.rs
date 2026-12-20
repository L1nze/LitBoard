//! 纯 UI 状态投影根结构与用户意图动作枚举（零数据库、网络与文件系统依赖）。

use crate::state_types::{
    AddPaperDraft, AgentPanelState, CitationStyle, EditPaperDraft, EntityHitView, ExportFormat,
    FolderItemView, LibraryScope, LibraryStatsView, PaperAnnotationView, PaperAttachmentView,
    PaperNoteView, ReaderTabView, ResultViewMode, RightPanelTab, StatusFilter, TagSummaryView,
};
use crate::theme::{ThemePreset, UiAppearance, UiLanguage};
use cpui::Sort;
use litboard_types::PaperId;
use std::collections::BTreeSet;

/// 文献表行与详情面板共用的文献投影。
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
    /// 期刊分区标签（如 `Q1` / `CCF-A`）。
    pub journal_rank: String,
    /// 阅读状态（`unread` / `reading`）。
    pub status: String,
    /// 评分（0–5）。
    pub rating: u8,
    /// DOI。
    pub doi: String,
    /// 摘要文本。
    pub abstract_text: String,
    /// 首条阅读笔记投影。
    pub notes: String,
    /// 标签列表。
    pub tags: Vec<String>,
    /// 所属目录列表。
    pub folder_ids: Vec<String>,
    /// 是否有本地 PDF 附件。
    pub has_local_pdf: bool,
    /// 是否有在线原文链接。
    pub has_online_link: bool,
    /// 附件详情列表。
    pub attachments: Vec<PaperAttachmentView>,
    /// PDF/EPUB 批注列表。
    pub annotations: Vec<PaperAnnotationView>,
    /// 是否在回收站中。
    pub deleted: bool,
    /// 最近阅读时间戳。
    pub last_read_at: Option<i64>,
}

/// 界面发出的纯意图动作，由 `litboard-app` 统一分发执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiAction {
    /// 切换顶层导航范围（全部/未分类/最近阅读/回收站）。
    SelectScope(LibraryScope),
    /// 切换中间阅读状态分段（全部/未读/在读）。
    SetStatusFilter(StatusFilter),
    /// 切换结果视图（文献/批注/笔记/附件）。
    SetResultView(ResultViewMode),
    /// 选中目录树节点。
    SelectFolder(Option<String>),
    /// 切换按标签筛选。
    ToggleTagFilter(String),
    /// 切换按年份柱子筛选。
    ToggleYearFilter(i64),
    /// 清除所有激活筛选条件。
    ClearAllFilters,
    /// 切换全文检索模式。
    ToggleFulltextSearch,
    /// 选中表格中的某篇文献。
    SelectPaper(Option<PaperId>),
    /// 切换右侧快速详情抽屉显隐。
    ToggleDetailDrawer(bool),
    /// 搜索词更新。
    SearchChanged(String),
    /// 切换策展视觉主题预设。
    SetThemePreset(ThemePreset),
    /// 快捷循环切换主题预设。
    CycleThemePreset,
    /// 切换外观主题。
    SetAppearance(UiAppearance),
    /// 切换界面语言。
    SetLanguage(UiLanguage),
    /// 请求打开原生导入文件对话框。
    RequestImportDialog,
    /// 请求打开导入文件夹对话框。
    RequestImportFolderDialog,
    /// 触发一键补全元数据。
    QuickEnrichMetadata,
    /// 提交粘贴 BibTeX 导入。
    SubmitPasteBibtex(String),
    /// 提交快速/手动新增文献。
    SubmitAddPaper(AddPaperDraft),
    /// 创建新文件夹。
    CreateFolder {
        /// 目录名称。
        name: String,
        /// 父目录 ID（根为空串）。
        parent_id: String,
    },
    /// 撤销最近一次库变更。
    Undo,
    /// 重做最近一次撤销。
    Redo,
    /// 切换同步状态检查。
    TriggerSyncCheck,
    /// 刷新导出预览文本。
    SelectExportFormat(ExportFormat),
    /// 执行导出并复制/落盘。
    ExecuteExport(ExportFormat),
    /// 复制当前文献引用键到剪贴板。
    CopyCitation(String),
    /// 复制指定样式的格式化引文到剪贴板。
    CopyFormattedCitation(PaperId, CitationStyle),
    /// 请求打开设置弹窗。
    OpenSettings,
    /// 关闭设置弹窗。
    CloseSettings,
    /// 触发更新检查入口。
    CheckUpdates,
    /// 载入演示示例数据。
    LoadDemoData,
    /// 双击或点击附件打开阅读标签页。
    OpenPaperReader(PaperId),
    /// 切换顶层标签页（`None` 为文献库，`Some(id)` 为阅读标签）。
    SelectTab(Option<String>),
    /// 关闭指定阅读标签页。
    CloseReaderTab(String),
    /// 阅读标签页翻到上一页。
    ReaderPrevPage(String),
    /// 阅读标签页翻到下一页。
    ReaderNextPage(String),
    /// 阅读标签页文内搜索。
    ReaderSearch(String, String),
    /// 切换右侧常驻面板。
    SetRightPanel(RightPanelTab),
    /// 收起或展开右侧栏。
    ToggleRightSidebar,
    /// 收起或展开左侧栏。
    ToggleLeftSidebar,
    /// 修改文献阅读状态。
    SetPaperStatus(PaperId, String),
    /// 修改文献星级评分。
    SetPaperRating(PaperId, u8),
    /// 切换文献所属文件夹。
    TogglePaperFolder(PaperId, String),
    /// 拖拽文献到目标文件夹（幂等加入，不误移出）。
    AssignPaperToFolder(PaperId, String),
    /// 保存右侧行内编辑的文献元数据与笔记。
    SavePaperEdits(EditPaperDraft),
    /// 为文献创建独立笔记。
    CreateNote {
        /// 关联文献标识。
        paper_id: PaperId,
        /// 笔记标题。
        title: String,
        /// 笔记正文。
        content: String,
    },
    /// 更新已有独立笔记正文。
    UpdateNote {
        /// 笔记标识。
        note_id: String,
        /// 新正文。
        content: String,
    },
    /// 确认软删除指定文献。
    ConfirmDeletePaper(PaperId),
    /// 从回收站恢复指定文献。
    RestorePaper(PaperId),
    /// 永久彻底删除回收站文献。
    PurgePaper(PaperId),
    /// 新建 AI 助手会话。
    CreateAgentSession,
    /// 切换 AI 助手历史会话。
    SelectAgentSession(String),
    /// 向 AI 助手发送用户输入。
    SendAgentPrompt(String),
    /// 打开多模态附件选择对话框（图片 / txt / md / pdf）。
    RequestAgentAttachmentDialog,
    /// 附加拖入或选中的本地多模态文件路径列表。
    AttachAgentPaths(Vec<String>),
    /// 移除指定下标的待发送多模态附件。
    RemovePendingAgentAttachment(usize),
    /// 循环切换 AI 助手权限模式。
    CycleAgentPermissionMode,
    /// 放弃未保存修改并退出。
    ConfirmQuit,
    /// 取消退出确认。
    CancelQuit,
}

/// 主界面持有的纯视图投影状态。
#[derive(Debug, Clone)]
pub struct UiViewState {
    /// 左侧顶层文献范围。
    pub scope: LibraryScope,
    /// 中间阅读状态分段筛选。
    pub status_filter: StatusFilter,
    /// 中间结果视图模式。
    pub result_view: ResultViewMode,
    /// 当前选中目录。
    pub selected_folder: Option<String>,
    /// 当前激活标签筛选。
    pub selected_tag: Option<String>,
    /// 当前激活年份柱子筛选。
    pub selected_year: Option<i64>,
    /// 是否开启全文检索。
    pub fulltext_enabled: bool,
    /// 全文检索状态提示。
    pub fulltext_status: String,
    /// 展开的目录集合。
    pub expanded_folders: BTreeSet<String>,
    /// 目录列表。
    pub folders: Vec<FolderItemView>,
    /// 常用标签汇总。
    pub tags: Vec<TagSummaryView>,
    /// 统计仪表盘数据。
    pub stats: LibraryStatsView,
    /// 当前可见文献行。
    pub visible_papers: Vec<PaperRowView>,
    /// 批注/笔记/附件/全文命中列表。
    pub entity_hits: Vec<EntityHitView>,
    /// 当前选中文献的关联独立笔记。
    pub selected_paper_notes: Vec<PaperNoteView>,
    /// 当前选中行下标。
    pub selected_row: Option<usize>,
    /// 当前表格排序状态。
    pub table_sort: Option<Sort>,
    /// 顶部搜索输入文本。
    pub search_query: String,
    /// 搜索框当前是否持有输入焦点。
    pub search_focused: bool,
    /// 是否收起左侧导航栏。
    pub left_sidebar_collapsed: bool,
    /// 左侧导航栏可拖拽宽度（像素）。
    pub left_sidebar_width: f32,
    /// 是否收起底部常用标签区。
    pub tags_collapsed: bool,
    /// 是否显示新建文件夹表单。
    pub new_folder_open: bool,
    /// 新建文件夹名称草稿。
    pub new_folder_name: String,
    /// 是否收起顶部统计面板。
    pub stats_collapsed: bool,
    /// 年份柱状图是否查看全部年份（否则近十年）。
    pub chart_all_years: bool,
    /// 是否收起右侧常驻多面板。
    pub right_sidebar_collapsed: bool,
    /// 右侧多面板可拖拽宽度（像素）。
    pub right_sidebar_width: f32,
    /// 当前右侧常驻面板。
    pub right_panel: RightPanelTab,
    /// 是否处于右侧详情行内编辑态。
    pub detail_editing: bool,
    /// 右侧详情阅读笔记是否处于预览态。
    pub notes_preview_mode: bool,
    /// 右侧详情行内编辑草稿。
    pub edit_draft: EditPaperDraft,
    /// 批注与笔记面板的新建笔记标题草稿。
    pub new_note_title: String,
    /// 批注与笔记面板的新建笔记正文草稿。
    pub new_note_content: String,
    /// 已打开的阅读标签页集合。
    pub reader_tabs: Vec<ReaderTabView>,
    /// 当前激活标签页（`None` 为文献库主视图）。
    pub active_tab_id: Option<String>,
    /// AI 助手面板状态。
    pub agent: AgentPanelState,
    /// 是否可撤销。
    pub can_undo: bool,
    /// 是否可重做。
    pub can_redo: bool,
    /// 同步状态文案。
    pub sync_status: String,
    /// 是否打开快速详情抽屉。
    pub detail_drawer_open: bool,
    /// 是否打开设置弹窗。
    pub settings_open: bool,
    /// 是否打开添加文献弹窗。
    pub add_dialog_open: bool,
    /// 添加文献表单草稿。
    pub add_draft: AddPaperDraft,
    /// 是否打开引用生成弹窗。
    pub cite_dialog_open: bool,
    /// 预渲染的四类引用结果 `(标签, 样式, 文本)`。
    pub citation_previews: Vec<(String, CitationStyle, String)>,
    /// 是否打开导出弹窗。
    pub export_dialog_open: bool,
    /// 当前选中导出格式。
    pub export_format: ExportFormat,
    /// 导出内容实时预览。
    pub export_preview: String,
    /// 是否打开粘贴 BibTeX 弹窗。
    pub paste_dialog_open: bool,
    /// 粘贴 BibTeX 文本框内容。
    pub paste_bibtex_text: String,
    /// 是否打开检索语法速查弹窗。
    pub search_help_open: bool,
    /// 是否打开浏览器扩展状态弹窗。
    pub bridge_dialog_open: bool,
    /// 是否打开退出确认弹窗。
    pub close_confirm_open: bool,
    /// 当前策展主题预设。
    pub theme_preset: ThemePreset,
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

    /// 返回当前是否存在任意激活的筛选条件。
    pub fn has_active_filters(&self) -> bool {
        !self.search_query.trim().is_empty()
            || self.status_filter != StatusFilter::All
            || self.selected_tag.is_some()
            || self.selected_year.is_some()
            || self.selected_folder.is_some()
            || self.fulltext_enabled
    }

    /// 将当前选中文献填入行内编辑草稿并进入编辑态。
    pub fn begin_inline_edit(&mut self) {
        if let Some(p) = self.selected_paper().cloned() {
            self.edit_draft = EditPaperDraft {
                paper_id: Some(p.id),
                title: p.title,
                authors: p.authors,
                year: p.year.map(|y| y.to_string()).unwrap_or_default(),
                venue: p.venue,
                doi: p.doi,
                tags: p.tags.join(", "),
                notes: p.notes,
            };
            self.detail_editing = true;
        }
    }
}
