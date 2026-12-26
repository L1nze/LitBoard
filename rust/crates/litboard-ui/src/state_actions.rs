//! 纯 UI 意图动作枚举（由 `litboard-ui` 产出、`litboard-app` 统一分发执行）。

use crate::{governance_types::GovAction, integration_state::IntegrationAction};
use crate::reader_types::ReaderAction;
use crate::settings_actions::SettingsAction;
use crate::state_types::{
    AddPaperDraft, AgentAction, CitationStyle, EditPaperDraft, ExportFormat, LibraryScope,
    ResultViewMode, RightPanelTab, StatusFilter,
};
use crate::theme::{ThemePreset, UiAppearance, UiLanguage};
use litboard_types::PaperId;
#[path = "state_actions/folder_drop.rs"]
mod folder_drop;
pub use folder_drop::FolderDropMode;
#[path = "state_actions/selection.rs"]
mod selection;
pub use selection::SelectionAction;

/// 界面发出的纯意图动作，由 `litboard-app` 统一分发执行。
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum UiAction {
    #[doc = "工作区标签与窗口操作。"] Workspace(crate::WorkspaceAction),
    /// 调研工作区操作。
    Discovery(crate::research_view::Action),
    /// 切换顶层导航范围（全部/未分类/最近阅读/回收站）。
    SelectScope(LibraryScope),
    /// 切换中间阅读状态分段（全部/未读/在读）。
    SetStatusFilter(StatusFilter),
    /// 切换结果视图（文献/批注/笔记/附件）。
    SetResultView(ResultViewMode),
    /// 打开实体命中的原始批注或笔记。
    OpenSearchHit(Box<crate::EntityHitView>),
    /// 回到实体命中所属的文献行。
    ShowSearchPaper(PaperId),
    /// 选中目录树节点。
    SelectFolder(Option<String>),
    /// 带修饰键的选择与批量拖动。
    Selection(SelectionAction),
    /// 切换按标签筛选。
    ToggleTagFilter(String),
    #[doc = "按全库统计切换年份。"] SelectChartYear(i64),
    #[doc = "在活动文献中查找完整引用键。"] SearchBibkeys(Vec<String>),
    #[doc = "组合现有年份和目录筛选。"] ToggleYearFilter(i64),
    #[doc = "清除所有激活筛选条件。"] ClearAllFilters,
    #[doc = "切换全文检索模式。"] ToggleFulltextSearch,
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
    /// 用户明确确认替换当前库并恢复 JSON 备份。
    ConfirmJsonRestore,
    /// 取消待确认的 JSON 备份恢复。
    CancelJsonRestore,
    /// 拖到文献行时附加文档，无目标时导入。
    DropLibraryFiles {
        #[doc = "落点文献 ID，空白处为 None。"] target: Option<PaperId>,
        #[doc = "窗口接收的文件路径。"] paths: Vec<std::path::PathBuf>,
    },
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
    /// 拖动文件夹调整排序、嵌套层级或移回根目录。
    MoveFolder {
        /// 被拖动的源文件夹 ID。
        source_id: String,
        /// 目标参考文件夹 ID（`RootEnd` 时为 `None`）。
        target_id: Option<String>,
        /// 落点模式（前插 / 嵌套 / 后插 / 移至根级）。
        mode: FolderDropMode,
    },
    /// 删除指定文件夹（文献保留不删除）。
    DeleteFolder(String),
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
    /// 4 分组设置中心与云同步对照弹窗意图动作。
    Settings(SettingsAction),
    /// 载入演示示例数据。
    LoadDemoData,
    /// 双击或点击附件打开阅读标签页。
    OpenPaperReader(PaperId),
    /// 打开指定文献阅读标签并直达指定 0 基页码（供全文命中页徽标点击直达）。
    OpenPaperAtPage { #[doc = "文献标识。"] paper_id: PaperId, #[doc = "0 基页码。"] page_index: usize },
    /// 按精确附件 ID 打开内置阅读器或外部默认程序。
    OpenAttachment {
        /// 文献标识。
        paper_id: PaperId,
        /// 附件标识。
        attachment_id: String,
    },
    /// 用系统默认外部程序打开指定或主附件。
    OpenAttachmentExternal {
        /// 文献标识。
        paper_id: PaperId,
        /// 可选附件标识（空则取主附件）。
        attachment_id: Option<String>,
    },
    /// 在系统文件管理器中定位指定或主附件。
    RevealAttachmentInFolder {
        /// 文献标识。
        paper_id: PaperId,
        /// 可选附件标识（空则取主附件）。
        attachment_id: Option<String>,
    },
    /// 请求弹出原生多选文件框为指定文献添加附件。
    RequestAttachFilesToPaper(PaperId),
    /// 将选中的本地文件路径收纳为文献受管附件。
    AttachFilesToPaper {
        /// 文献标识。
        paper_id: PaperId,
        /// 源文件路径列表。
        paths: Vec<String>,
    },
    /// 将指定 PDF 附件设为文献主 PDF。
    SetPrimaryAttachment {
        /// 文献标识。
        paper_id: PaperId,
        /// 附件标识。
        attachment_id: String,
    },
    /// 从文献解除附件关联（不删除磁盘文件，可撤销）。
    RemoveAttachment {
        /// 文献标识。
        paper_id: PaperId,
        /// 附件标识。
        attachment_id: String,
    },
    /// 提取单篇文献全部本地 PDF/EPUB 写入全文索引。
    BuildPaperFulltext(PaperId),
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
    #[doc = "切换右侧常驻面板。"] SetRightPanel(RightPanelTab),
    #[doc = "切换论文详情指定分组的折叠状态。"] ToggleDetailSection(String),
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
    #[doc = "仅修改指定文献的标签。"] SetPaperTags(PaperId, Vec<String>),
    #[doc = "提交正在编辑的笔记草稿。"] SaveNoteDrafts,
    #[doc = "保存旧草稿后切换阅读器笔记。"] SelectWorkbenchNote(String),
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
    /// 保存阅读器内嵌笔记面板正文修改（持久化至 SQLite 并支持撤销）。
    UpdateNoteContent {
        #[doc = "笔记标识。"] note_id: String,
        #[doc = "更新后的 Markdown 正文。"] content: String,
    },
    /// 删除单条文献批注（持久化至 SQLite 并支持完整撤销）。
    DeletePaperAnnotation {
        /// 文献标识。
        paper_id: PaperId,
        /// 批注标识。
        annotation_id: String,
    },
    /// 行内更新单条批注评论备注。
    UpdateAnnotationComment {
        /// 文献标识。
        paper_id: PaperId,
        /// 批注标识。
        annotation_id: String,
        /// 评论新内容。
        comment: String,
    },
    /// 为单条批注添加标签并持久化。
    AddAnnotationTag {
        /// 文献标识。
        paper_id: PaperId,
        /// 批注标识。
        annotation_id: String,
        /// 待新增标签名。
        tag: String,
    },
    /// 移除单条批注上的指定标签并持久化。
    RemoveAnnotationTag {
        /// 文献标识。
        paper_id: PaperId,
        /// 批注标识。
        annotation_id: String,
        /// 待移除标签名。
        tag: String,
    },
    /// 将多选批注批量追加到目标笔记（目标为空时追加首条笔记或新建笔记）。
    BatchAnnotationsToNote {
        /// 文献标识。
        paper_id: PaperId,
        /// 选中的批注 ID 列表。
        annotation_ids: Vec<String>,
        /// 可选目标笔记 ID。
        target_note_id: Option<String>,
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
    /// AI 助手扩展运行时与历史管理动作。
    Agent(AgentAction),
    /// 外部集成动作（浏览器扩展桥、Word 写作、在线补全与引文网络图）。
    Integration(IntegrationAction),
    /// 文献库治理与批量操作子动作。
    Governance(GovAction),
    /// 交互式阅读器子动作（位图缩放、跳转、批注摘录、翻译与 OCR）。
    Reader(ReaderAction),
    /// 独立 EPUB 阅读器子动作（字号、目录、主题、全书检索、CFI 批注与朗读）。
    Epub { #[doc = "标签 ID。"] tab_id: String, #[doc = "EPUB 意图动作。"] action: crate::epub_reader::EpubAction },
    #[doc = "放弃未保存修改并退出。"] ConfirmQuit,
    #[doc = "取消退出确认。"] CancelQuit,
    #[doc = "请求从磁盘重新加载数据库。"] ReloadLibrary,
    #[doc = "确认放弃未保存修改并重载。"] ConfirmReloadLibrary,
    #[doc = "取消重载并保留未保存修改。"] CancelReloadLibrary,
}
