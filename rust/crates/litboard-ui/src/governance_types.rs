//! 文献库治理与批量操作纯视图状态投影定义（零 IO 依赖）。

pub use crate::governance_actions::GovAction;
#[path = "governance_bulk_types.rs"]
mod bulk_types;
pub use bulk_types::{BulkEditDraft, BulkField, PaperBatchChange, PaperBatchReview, PaperFieldEdits, PdfRenameSource};
use litboard_types::PaperId;
use std::collections::BTreeSet;

/// 查重分组中的单篇候选文献投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DedupePaperItem {
    /// 文献标识。
    pub id: PaperId,
    /// 标题。
    pub title: String,
    /// 作者摘要。
    pub authors: String,
    /// 出版年份。
    pub year: Option<i64>,
    /// DOI。
    pub doi: String,
    /// `litboard-core` 元数据完整度评分。
    pub score: usize,
    /// 是否含本地 PDF 附件。
    pub has_pdf: bool,
    /// 标签数量。
    pub tag_count: usize,
    /// 关联笔记与批注数量。
    pub note_count: usize,
}

/// 疑似重复文献组投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DedupeGroupView {
    /// 分组键。
    pub group_key: String,
    /// 命中依据（`PDF 指纹` / `DOI`）。
    pub reason: String,
    /// 当前选中保留的主条目 ID。
    pub keep_id: PaperId,
    /// 同组候选文献列表。
    pub items: Vec<DedupePaperItem>,
}

/// 作者变体条目投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorVariantItem {
    /// 原始作者写法。
    pub name: String,
    /// 全库命中篇数。
    pub count: usize,
    /// 是否勾选参与合并。
    pub selected: bool,
}

/// 作者变体分组投影。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorGroupView {
    /// 归一化分组键。
    pub group_key: String,
    /// 目标规范作者名。
    pub canonical: String,
    /// 该组下全部原始变体。
    pub variants: Vec<AuthorVariantItem>,
}

#[path = "query_builder_types.rs"]
mod query_builder_types;
pub use query_builder_types::{QueryCondRow, QueryField, QueryJoin, build_query_expression};

/// 相关文献轻量投影（用于详情互链列表与选择弹窗）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedPaperView {
    /// 文献标识。
    pub id: PaperId,
    /// 标题。
    pub title: String,
    /// 作者摘要。
    pub authors: String,
    /// 年份。
    pub year: Option<i64>,
}

/// 通知中心单条错误或警告记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueItemView {
    /// 递增序号。
    pub id: u64,
    /// 级别（`error` / `warn`）。
    pub level: String,
    /// 详情文案。
    pub message: String,
    /// 简短时间标签。
    pub time_label: String,
}

/// 左侧栏「已保存检索」投影条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSearchItemView {
    /// 检索记录唯一 ID。
    pub id: String,
    /// 显示名称。
    pub name: String,
    /// `litboard-query` 检索表达式。
    pub query: String,
}

#[path = "folder_delete_review.rs"]
mod folder_delete;
pub use folder_delete::FolderDeleteReview;

/// 治理与批量操作子状态集合（挂载于 `UiViewState.gov`）。
#[derive(Debug, Clone)]
pub struct GovernanceState {
    /// 当前多选勾选的文献 ID 集合。
    pub checked_ids: BTreeSet<PaperId>,
    /// 新建文件夹的父目录（根级使用 None）。
    pub new_folder_parent: Option<String>,
    /// 文件夹重命名草稿（目录 ID、新名称）。
    pub folder_rename: Option<(String, String)>,
    /// 请求删除的目录预览，确认后才提交。
    pub folder_delete: Option<FolderDeleteReview>,
    /// 待确认文献删除（永久删除标志与目标集合）。
    pub paper_delete: Option<(bool, Vec<PaperId>)>,
    /// 批量编辑弹窗开关与草稿。
    pub bulk_edit_open: bool,
    /// 冻结的编辑表单文献 ID。
    pub bulk_edit_ids: Vec<PaperId>,
    /// 当前编辑的字段。
    pub bulk_edit_field: BulkField,
    /// 已修改的字段草稿。
    pub bulk_fields: PaperFieldEdits,
    /// 暂存确认前的操作与影响预览。
    pub paper_batch_review: Option<PaperBatchReview>,
    /// 待确认移除的文献、附件和名称。
    pub attachment_remove: Option<(PaperId, String, String)>,
    /// 待重命名的冻结主附件。
    pub paper_pdf_rename: Vec<PdfRenameSource>,
    /// 单篇主 PDF 的模板草稿。
    pub paper_pdf_template: String,
    /// 库内查重与合并弹窗开关。
    pub dedupe_open: bool,
    /// 查重分组列表。
    pub dedupe_groups: Vec<DedupeGroupView>,
    /// 作者合并弹窗开关。
    pub author_merge_open: bool,
    /// 作者变体分组列表。
    pub author_groups: Vec<AuthorGroupView>,
    /// 标签管理弹窗开关。
    pub tag_manager_open: bool,
    /// 正在重命名的源标签名。
    pub tag_rename_from: String,
    /// 重命名目标新名称草稿。
    pub tag_rename_to: String,
    /// 勾选待合并的源标签集合。
    pub tag_merge_selected: BTreeSet<String>,
    /// 合并目标标签名称草稿。
    pub tag_merge_target: String,
    /// 可视化查询构建器弹窗开关。
    pub query_builder_open: bool,
    /// 查询构建器条件行。
    pub query_rows: Vec<QueryCondRow>,
    /// 相关文献选择弹窗开关。
    pub related_picker_open: bool,
    /// 相关文献选择弹窗搜索词。
    pub related_search: String,
    /// 当前选中文献的已关联相关文献列表。
    pub selected_related: Vec<RelatedPaperView>,
    /// 库内全部活跃文献轻量目录（供相关文献选择弹窗筛选）。
    pub all_active_refs: Vec<RelatedPaperView>,
    /// 快捷键速查弹窗开关。
    pub shortcuts_open: bool,
    /// 通知中心弹窗开关。
    pub issues_open: bool,
    /// 最近最多 20 条错误与警告记录。
    pub issues: Vec<IssueItemView>,
    /// 已保存智能检索列表（持久化于 SQLite `saved_searches`）。
    pub saved_searches: Vec<SavedSearchItemView>,
    /// 是否折叠已保存检索区块。
    pub saved_searches_collapsed: bool,
    /// 是否展开「保存当前检索」命名表单。
    pub save_search_open: bool,
    /// 新建已保存检索名称草稿。
    pub save_search_name: String,
    /// 文献表「列设置」弹窗开关。
    pub columns_open: bool,
    /// 是否显示扩展列：标签。
    pub show_col_tags: bool,
    /// 是否显示扩展列：添加时间。
    pub show_col_added: bool,
    /// 是否显示扩展列：修改时间。
    pub show_col_updated: bool,
    /// 是否显示扩展列：DOI。
    pub show_col_doi: bool,
    /// 批量重命名 PDF 弹窗开关。
    pub bulk_rename_open: bool,
    /// 批量重命名 PDF 模板草稿。
    pub bulk_rename_template: String,
    /// 按 bibkey 检索快捷弹窗开关。
    pub bibkey_search_open: bool,
    /// 按 bibkey 检索输入草稿。
    pub bibkey_input: String,
    /// 当前活动库的引用键建议。
    pub bibkey_choices: Vec<String>,
    /// 清空全部数据二次确认弹窗开关。
    pub clear_all_open: bool,
    /// 清空全部数据二次确认输入框。
    pub clear_all_confirm_text: String,
}

impl Default for GovernanceState {
    /// 初始化文献治理弹窗、选择状态及默认编辑模板。
    fn default() -> Self {
        Self {
            checked_ids: BTreeSet::new(), bulk_edit_open: false,
            bulk_edit_ids: Vec::new(), bulk_edit_field: BulkField::default(), bulk_fields: PaperFieldEdits::new(),
            paper_batch_review: None, attachment_remove: None, paper_pdf_rename: Vec::new(), paper_pdf_template: String::new(),
            new_folder_parent: None, folder_rename: None, folder_delete: None, paper_delete: None,
            dedupe_open: false, dedupe_groups: Vec::new(), author_merge_open: false,
            author_groups: Vec::new(), tag_manager_open: false, tag_rename_from: String::new(),
            tag_rename_to: String::new(), tag_merge_selected: BTreeSet::new(),
            tag_merge_target: String::new(), query_builder_open: false,
            query_rows: vec![QueryCondRow::default()], related_picker_open: false,
            related_search: String::new(), selected_related: Vec::new(),
            all_active_refs: Vec::new(), shortcuts_open: false, issues_open: false,
            issues: Vec::new(), saved_searches: Vec::new(), saved_searches_collapsed: false,
            save_search_open: false, save_search_name: String::new(), columns_open: false,
            show_col_tags: false, show_col_added: false, show_col_updated: false,
            show_col_doi: false, bulk_rename_open: false,
            bulk_rename_template: "{author} - {year} - {title}".into(),
            bibkey_search_open: false, bibkey_input: String::new(), bibkey_choices: Vec::new(),
            clear_all_open: false, clear_all_confirm_text: String::new(),
        }
    }
}

impl GovernanceState {
    /// 返回是否存在任意已打开的治理弹窗。
    pub fn any_dialog_open(&self) -> bool {
        self.bulk_edit_open || self.paper_batch_review.is_some() || self.attachment_remove.is_some()
            || !self.paper_pdf_rename.is_empty() || self.dedupe_open || self.author_merge_open || self.tag_manager_open
            || self.query_builder_open || self.related_picker_open || self.shortcuts_open
            || self.issues_open || self.columns_open || self.bulk_rename_open
            || self.bibkey_search_open || self.clear_all_open
            || self.folder_rename.is_some() || self.folder_delete.is_some() || self.paper_delete.is_some()
    }
}
