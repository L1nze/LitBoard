//! 纯 UI 状态投影根结构与用户意图动作枚举（零数据库、网络与文件系统依赖）。

use crate::governance_types::GovernanceState;
pub use crate::state_actions::UiAction;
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
    /// 添加时间戳（毫秒，供扩展列显示）。
    pub added_at: i64,
    /// 修改时间戳（毫秒，供扩展列显示）。
    pub updated_at: i64,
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
    /// 文献库治理、多选批量操作、查询构建器、互链与通知中心子状态。
    pub gov: GovernanceState,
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
