//! 纯 UI 状态投影根结构与用户意图动作枚举（零数据库、网络与文件系统依赖）。

use crate::integration_state::{IntegrationAction, IntegrationViewState};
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
    #[doc = "文献标识。"] pub id: PaperId,
    #[doc = "引用键。"] pub citekey: String,
    #[doc = "标题。"] pub title: String,
    #[doc = "作者摘要串。"] pub authors: String,
    #[doc = "出版年份。"] pub year: Option<i64>,
    #[doc = "期刊或会议名。"] pub venue: String,
    #[doc = "期刊分区标签（如 `Q1` / `CCF-A`）。"] pub journal_rank: String,
    #[doc = "阅读状态（`unread` / `reading`）。"] pub status: String,
    #[doc = "评分（0–5）。"] pub rating: u8,
    #[doc = "DOI。"] pub doi: String,
    #[doc = "摘要文本。"] pub abstract_text: String,
    #[doc = "首条阅读笔记投影。"] pub notes: String,
    #[doc = "标签列表。"] pub tags: Vec<String>,
    #[doc = "所属目录列表。"] pub folder_ids: Vec<String>,
    #[doc = "是否有本地 PDF 附件。"] pub has_local_pdf: bool,
    #[doc = "是否有在线原文链接。"] pub has_online_link: bool,
    #[doc = "附件详情列表。"] pub attachments: Vec<PaperAttachmentView>,
    #[doc = "PDF/EPUB 批注列表。"] pub annotations: Vec<PaperAnnotationView>,
    #[doc = "是否在回收站中。"] pub deleted: bool,
    #[doc = "最近阅读时间戳。"] pub last_read_at: Option<i64>,
}

/// 界面发出的纯意图动作，由 `litboard-app` 统一分发执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiAction {
    #[doc = "切换顶层导航范围（全部/未分类/最近阅读/回收站）。"] SelectScope(LibraryScope),
    #[doc = "切换中间阅读状态分段（全部/未读/在读）。"] SetStatusFilter(StatusFilter),
    #[doc = "切换结果视图（文献/批注/笔记/附件）。"] SetResultView(ResultViewMode),
    #[doc = "选中目录树节点。"] SelectFolder(Option<String>),
    #[doc = "切换按标签筛选。"] ToggleTagFilter(String),
    #[doc = "切换按年份柱子筛选。"] ToggleYearFilter(i64),
    #[doc = "清除所有激活筛选条件。"] ClearAllFilters,
    #[doc = "切换全文检索模式。"] ToggleFulltextSearch,
    #[doc = "选中表格中的某篇文献。"] SelectPaper(Option<PaperId>),
    #[doc = "切换右侧快速详情抽屉显隐。"] ToggleDetailDrawer(bool),
    #[doc = "搜索词更新。"] SearchChanged(String),
    #[doc = "切换策展视觉主题预设。"] SetThemePreset(ThemePreset),
    #[doc = "快捷循环切换主题预设。"] CycleThemePreset,
    #[doc = "切换外观主题。"] SetAppearance(UiAppearance),
    #[doc = "切换界面语言。"] SetLanguage(UiLanguage),
    #[doc = "请求打开原生导入文件对话框。"] RequestImportDialog,
    #[doc = "请求打开导入文件夹对话框。"] RequestImportFolderDialog,
    #[doc = "触发一键补全元数据。"] QuickEnrichMetadata,
    #[doc = "提交粘贴 BibTeX 导入。"] SubmitPasteBibtex(String),
    #[doc = "提交快速/手动新增文献。"] SubmitAddPaper(AddPaperDraft),
    /// 创建新文件夹。
    CreateFolder {
        #[doc = "目录名称。"] name: String,
        #[doc = "父目录 ID（根为空串）。"] parent_id: String,
    },
    #[doc = "撤销最近一次库变更。"] Undo,
    #[doc = "重做最近一次撤销。"] Redo,
    #[doc = "切换同步状态检查。"] TriggerSyncCheck,
    #[doc = "刷新导出预览文本。"] SelectExportFormat(ExportFormat),
    #[doc = "执行导出并复制/落盘。"] ExecuteExport(ExportFormat),
    #[doc = "复制当前文献引用键到剪贴板。"] CopyCitation(String),
    #[doc = "复制指定样式的格式化引文到剪贴板。"] CopyFormattedCitation(PaperId, CitationStyle),
    #[doc = "请求打开设置弹窗。"] OpenSettings,
    #[doc = "关闭设置弹窗。"] CloseSettings,
    #[doc = "触发更新检查入口。"] CheckUpdates,
    #[doc = "载入演示示例数据。"] LoadDemoData,
    #[doc = "双击或点击附件打开阅读标签页。"] OpenPaperReader(PaperId),
    #[doc = "切换顶层标签页（`None` 为文献库，`Some(id)` 为阅读标签）。"] SelectTab(Option<String>),
    #[doc = "关闭指定阅读标签页。"] CloseReaderTab(String),
    #[doc = "阅读标签页翻到上一页。"] ReaderPrevPage(String),
    #[doc = "阅读标签页翻到下一页。"] ReaderNextPage(String),
    #[doc = "阅读标签页文内搜索。"] ReaderSearch(String, String),
    #[doc = "切换右侧常驻面板。"] SetRightPanel(RightPanelTab),
    #[doc = "收起或展开右侧栏。"] ToggleRightSidebar,
    #[doc = "收起或展开左侧栏。"] ToggleLeftSidebar,
    #[doc = "修改文献阅读状态。"] SetPaperStatus(PaperId, String),
    #[doc = "修改文献星级评分。"] SetPaperRating(PaperId, u8),
    #[doc = "切换文献所属文件夹。"] TogglePaperFolder(PaperId, String),
    #[doc = "拖拽文献到目标文件夹（幂等加入，不误移出）。"] AssignPaperToFolder(PaperId, String),
    #[doc = "保存右侧行内编辑的文献元数据与笔记。"] SavePaperEdits(EditPaperDraft),
    /// 为文献创建独立笔记。
    CreateNote {
        #[doc = "关联文献标识。"] paper_id: PaperId,
        #[doc = "笔记标题。"] title: String,
        #[doc = "笔记正文。"] content: String,
    },
    /// 更新已有独立笔记正文。
    UpdateNote {
        #[doc = "笔记标识。"] note_id: String,
        #[doc = "新正文。"] content: String,
    },
    #[doc = "确认软删除指定文献。"] ConfirmDeletePaper(PaperId),
    #[doc = "从回收站恢复指定文献。"] RestorePaper(PaperId),
    #[doc = "永久彻底删除回收站文献。"] PurgePaper(PaperId),
    #[doc = "新建 AI 助手会话。"] CreateAgentSession,
    #[doc = "切换 AI 助手历史会话。"] SelectAgentSession(String),
    #[doc = "向 AI 助手发送用户输入。"] SendAgentPrompt(String),
    #[doc = "打开多模态附件选择对话框（图片 / txt / md / pdf）。"] RequestAgentAttachmentDialog,
    #[doc = "附加拖入或选中的本地多模态文件路径列表。"] AttachAgentPaths(Vec<String>),
    #[doc = "移除指定下标的待发送多模态附件。"] RemovePendingAgentAttachment(usize),
    #[doc = "循环切换 AI 助手权限模式。"] CycleAgentPermissionMode,
    #[doc = "外部集成动作（浏览器扩展桥、Word 写作、在线补全与引文网络图）。"] Integration(IntegrationAction),
    #[doc = "放弃未保存修改并退出。"] ConfirmQuit,
    #[doc = "取消退出确认。"] CancelQuit,
}

/// 主界面持有的纯视图投影状态。
#[derive(Debug, Clone)]
pub struct UiViewState {
    #[doc = "左侧顶层文献范围。"] pub scope: LibraryScope,
    #[doc = "中间阅读状态分段筛选。"] pub status_filter: StatusFilter,
    #[doc = "中间结果视图模式。"] pub result_view: ResultViewMode,
    #[doc = "当前选中目录。"] pub selected_folder: Option<String>,
    #[doc = "当前激活标签筛选。"] pub selected_tag: Option<String>,
    #[doc = "当前激活年份柱子筛选。"] pub selected_year: Option<i64>,
    #[doc = "是否开启全文检索。"] pub fulltext_enabled: bool,
    #[doc = "全文检索状态提示。"] pub fulltext_status: String,
    #[doc = "展开的目录集合。"] pub expanded_folders: BTreeSet<String>,
    #[doc = "目录列表。"] pub folders: Vec<FolderItemView>,
    #[doc = "常用标签汇总。"] pub tags: Vec<TagSummaryView>,
    #[doc = "统计仪表盘数据。"] pub stats: LibraryStatsView,
    #[doc = "当前可见文献行。"] pub visible_papers: Vec<PaperRowView>,
    #[doc = "批注/笔记/附件/全文命中列表。"] pub entity_hits: Vec<EntityHitView>,
    #[doc = "当前选中文献的关联独立笔记。"] pub selected_paper_notes: Vec<PaperNoteView>,
    #[doc = "当前选中行下标。"] pub selected_row: Option<usize>,
    #[doc = "当前表格排序状态。"] pub table_sort: Option<Sort>,
    #[doc = "顶部搜索输入文本。"] pub search_query: String,
    #[doc = "搜索框当前是否持有输入焦点。"] pub search_focused: bool,
    #[doc = "是否收起左侧导航栏。"] pub left_sidebar_collapsed: bool,
    #[doc = "左侧导航栏可拖拽宽度（像素）。"] pub left_sidebar_width: f32,
    #[doc = "是否收起底部常用标签区。"] pub tags_collapsed: bool,
    #[doc = "是否显示新建文件夹表单。"] pub new_folder_open: bool,
    #[doc = "新建文件夹名称草稿。"] pub new_folder_name: String,
    #[doc = "是否收起顶部统计面板。"] pub stats_collapsed: bool,
    #[doc = "年份柱状图是否查看全部年份（否则近十年）。"] pub chart_all_years: bool,
    #[doc = "是否收起右侧常驻多面板。"] pub right_sidebar_collapsed: bool,
    #[doc = "右侧多面板可拖拽宽度（像素）。"] pub right_sidebar_width: f32,
    #[doc = "当前右侧常驻面板。"] pub right_panel: RightPanelTab,
    #[doc = "是否处于右侧详情行内编辑态。"] pub detail_editing: bool,
    #[doc = "右侧详情阅读笔记是否处于预览态。"] pub notes_preview_mode: bool,
    #[doc = "右侧详情行内编辑草稿。"] pub edit_draft: EditPaperDraft,
    #[doc = "批注与笔记面板的新建笔记标题草稿。"] pub new_note_title: String,
    #[doc = "批注与笔记面板的新建笔记正文草稿。"] pub new_note_content: String,
    #[doc = "已打开的阅读标签页集合。"] pub reader_tabs: Vec<ReaderTabView>,
    #[doc = "当前激活标签页（`None` 为文献库主视图）。"] pub active_tab_id: Option<String>,
    #[doc = "AI 助手面板状态。"] pub agent: AgentPanelState,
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
    #[doc = "导出内容实时预览。"] pub export_preview: String,
    #[doc = "是否打开粘贴 BibTeX 弹窗。"] pub paste_dialog_open: bool,
    #[doc = "粘贴 BibTeX 文本框内容。"] pub paste_bibtex_text: String,
    #[doc = "是否打开检索语法速查弹窗。"] pub search_help_open: bool,
    #[doc = "是否打开浏览器扩展状态弹窗。"] pub bridge_dialog_open: bool,
    #[doc = "是否打开退出确认弹窗。"] pub close_confirm_open: bool,
    #[doc = "当前策展主题预设。"] pub theme_preset: ThemePreset,
    #[doc = "当前外观主题。"] pub appearance: UiAppearance,
    #[doc = "当前界面语言。"] pub language: UiLanguage,
    #[doc = "凭据后端名称展示。"] pub credential_backend: String,
    #[doc = "更新状态文案展示。"] pub update_status_text: String,
    #[doc = "顶部深链或状态提示条。"] pub status_banner: Option<String>,
    #[doc = "是否存在未保存变更。"] pub dirty: bool,
    #[doc = "外部集成弹窗与后台任务投影状态。"] pub integrations: IntegrationViewState,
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
