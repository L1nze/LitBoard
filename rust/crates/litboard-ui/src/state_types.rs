//! 纯 UI 视图子结构与枚举定义（统计投影、标签、批注、笔记与阅读标签）。

pub use crate::ai_state::{
    AgentAction, AgentApprovalView, AgentAttachmentChipView, AgentGraphSummaryView,
    AgentMessageView, AgentPanelState, AgentPlanStepView, AgentPlanView, AgentProviderPresetView,
    AgentReasoningEffort, AgentSessionSummaryView, AgentToolCallView,
};
pub use crate::reader_types::{ReaderAction, ReaderTabView};
use litboard_types::PaperId;

/// 左侧顶层文献导航范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum LibraryScope {
    /// 全部未删除文献。
    #[default]
    All,
    /// 未归入任何文件夹的文献。
    Unfiled,
    /// 按最近打开阅读时间排序的文献。
    Recent,
    /// 回收站软删除文献。
    Trash,
}

/// 中间筛选栏阅读状态分段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum StatusFilter {
    /// 全部状态。
    #[default]
    All,
    /// 未读文献。
    Unread,
    /// 在读文献。
    Reading,
}

impl StatusFilter {
    /// 返回分段控件索引。
    pub const fn as_index(self) -> usize { match self { Self::All => 0, Self::Unread => 1, Self::Reading => 2 } }
    /// 从索引还原状态筛选。
    pub const fn from_index(idx: usize) -> Self { match idx { 1 => Self::Unread, 2 => Self::Reading, _ => Self::All } }
}

/// 检索结果视图切换（对齐发布版 文献 / 批注 / 笔记 / 附件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ResultViewMode {
    /// 文献矩阵表。
    #[default]
    Papers,
    /// 批注命中列表。
    Annotations,
    /// 独立笔记命中列表。
    Notes,
    /// 附件命中列表。
    Attachments,
}

impl ResultViewMode {
    /// 返回分段控件索引。
    pub const fn as_index(self) -> usize {
        match self { Self::Papers => 0, Self::Annotations => 1, Self::Notes => 2, Self::Attachments => 3 }
    }

    /// 从索引还原结果视图模式。
    pub const fn from_index(idx: usize) -> Self {
        match idx { 1 => Self::Annotations, 2 => Self::Notes, 3 => Self::Attachments, _ => Self::Papers }
    }
}

/// 右侧常驻多面板标识（由最右 42px 图标轨切换）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightPanelTab {
    /// 文献详情面板。
    #[default]
    Detail,
    /// AI 助手面板。
    AiAssistant,
    /// 批注与笔记面板。
    AnnotationsNotes,
}

/// 导出格式选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    /// BibTeX 格式。
    #[default]
    Bibtex,
    /// RIS 格式。
    Ris,
    /// CSL-JSON 格式。
    CslJson,
    /// CSV 格式（Excel 兼容 UTF-8 BOM）。
    Csv,
    /// LitBoard JSON 备份。
    JsonBackup,
}

/// 引文样式选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CitationStyle {
    /// APA 第 7 版。
    #[default]
    Apa,
    /// GB/T 7714-2015 国标格式。
    Gbt7714,
    /// MLA 第 9 版。
    Mla,
    /// BibTeX 源码块。
    Bibtex,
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
    /// 目录下活跃文献数。
    pub count: usize,
}

/// 左侧常用标签汇总投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagSummaryView {
    /// 标签名。
    pub name: String,
    /// 命中篇数。
    pub count: usize,
    /// 可选自定义颜色十六进制值。
    pub color_hex: Option<u32>,
}

/// 单年份发表柱状图桶。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YearBucketView {
    /// 年份。
    pub year: i64,
    /// 文献篇数。
    pub count: usize,
}

/// 顶部可收起学术统计面板投影。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibraryStatsView {
    /// 活跃文献总数。
    pub total_active: usize,
    /// 近 30 天加入的活跃文献数。
    pub added_last_30_days: usize,
    /// 未读篇数。
    pub unread_count: usize,
    /// 在读篇数。
    pub reading_count: usize,
    /// 未分类篇数。
    pub unfiled_count: usize,
    /// 最近阅读篇数。
    pub recent_count: usize,
    /// 回收站篇数。
    pub trash_count: usize,
    /// 含本地 PDF 附件篇数。
    pub local_pdf_count: usize,
    /// 本地 PDF 覆盖百分比（0–100）。
    pub pdf_coverage_pct: u8,
    /// 五项元数据平均完整度（0–100）。
    pub metadata_completeness_pct: u8,
    /// 缺 DOI 篇数。
    pub missing_doi_count: usize,
    /// 缺摘要篇数。
    pub missing_abstract_count: usize,
    /// 按年份排序的柱状图数据。
    pub year_buckets: Vec<YearBucketView>,
    /// 峰值年份与篇数。
    pub peak_year: Option<(i64, usize)>,
}

/// 单条文献附件投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperAttachmentView {
    /// 附件标识。
    pub id: String,
    /// 类型（`pdf` / `epub` / `snapshot` / `other`）。
    pub kind: String,
    /// 文件名。
    pub file_name: String,
    /// 本机路径。
    pub path: String,
    /// 云端对象名（未下载到本机时展示云端提示）。
    pub cloud_name: String,
    /// 是否本地可读。
    pub is_local: bool,
    /// 是否为主 PDF 附件。
    pub is_primary: bool,
}

/// 单条 PDF/EPUB 批注投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperAnnotationView {
    /// 批注标识。
    pub id: String,
    /// 类型（`highlight` / `underline` / `note`）。
    pub kind: String,
    /// 颜色十六进制。
    pub color_hex: u32,
    /// 页码或章节标签。
    pub page_label: String,
    /// 摘录正文。
    pub text: String,
    /// 评论备注。
    pub comment: String,
}

/// 独立笔记投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperNoteView {
    /// 笔记标识。
    pub id: String,
    /// 所属文献标识。
    pub paper_id: String,
    /// 笔记标题。
    pub title: String,
    /// Markdown 正文。
    pub content: String,
    /// 正文编辑后需保存原始 HTML。
    pub legacy_html: bool,
}

/// 批注/笔记/附件/全文命中的跨文献结果条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityHitView {
    /// 所属文献，独立主题笔记为空。
    pub paper_id: Option<PaperId>,
    /// 批注、笔记或附件的稳定标识。
    pub entity_id: String,
    /// 可选关联附件标识（附件结果视图点击直达）。
    pub attachment_id: Option<String>,
    /// 所属文献标题。
    pub paper_title: String,
    /// 类型或页码徽标。
    pub badge: String,
    /// 条目标题。
    pub title: String,
    /// 摘要片段。
    pub snippet: String,
}
/// 右侧文献详情完整 16 字段编辑草稿。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditPaperDraft {
    #[doc = "正在编辑的文献 ID。"] pub paper_id: Option<PaperId>,
    #[doc = "标题草稿。"] pub title: String,
    #[doc = "作者草稿（逗号或分号分隔）。"] pub authors: String,
    #[doc = "年份草稿。"] pub year: String,
    #[doc = "条目类型草稿（`article` 等 12 类）。"] pub entry_type: String,
    #[doc = "期刊或会议草稿。"] pub venue: String,
    #[doc = "卷号草稿。"] pub volume: String,
    #[doc = "期号草稿。"] pub issue: String,
    #[doc = "页码草稿。"] pub pages: String,
    #[doc = "语种草稿。"] pub language: String,
    #[doc = "出版商草稿。"] pub publisher: String,
    #[doc = "ISSN 草稿。"] pub issn: String,
    #[doc = "ISBN 草稿。"] pub isbn: String,
    #[doc = "DOI 草稿。"] pub doi: String,
    #[doc = "原文链接 URL 草稿。"] pub url: String,
    #[doc = "Citekey 引用键草稿。"] pub citekey: String,
    #[doc = "摘要草稿。"] pub abstract_text: String,
    #[doc = "标签草稿（逗号分隔）。"] pub tags: String,
    #[doc = "阅读笔记草稿。"] pub notes: String,
    #[doc = "是否展开更多元数据折叠区。"] pub more_expanded: bool,
}

/// 快速添加/手动录入文献草稿。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddPaperDraft {
    #[doc = "DOI / arXiv / 标题快速输入。"] pub quick_input: String,
    #[doc = "标题。"] pub title: String,
    #[doc = "作者。"] pub authors: String,
    #[doc = "年份。"] pub year: String,
    #[doc = "期刊或会议。"] pub venue: String,
    #[doc = "DOI。"] pub doi: String,
    #[doc = "卷。"] pub volume: String,
    #[doc = "期。"] pub issue: String,
    #[doc = "页码。"] pub pages: String,
    #[doc = "期刊标识。"] pub issn: String,
    #[doc = "书籍标识。"] pub isbn: String,
    #[doc = "出版社。"] pub publisher: String,
    #[doc = "原文链接。"] pub url: String,
    #[doc = "被引次数。"] pub citations: String,
    #[doc = "引用来源。"] pub citation_source: String,
    #[doc = "开放获取链接。"] pub oa_url: String,
    #[doc = "OpenAlex 标识。"] pub openalex_id: String,
    #[doc = "是否切为手动完整录入表单。"] pub manual_mode: bool,
}
