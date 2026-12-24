//! 治理工具与批量操作意图动作枚举及可视化查询表达式编译函数。

use crate::governance_types::{BulkEditDraft, BulkField, PaperBatchChange, PdfRenameSource};
use crate::state_types::ExportFormat;
use litboard_types::PaperId;

/// 治理工具与批量操作意图动作集合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GovAction {
    /// 勾选或取消勾选单篇文献。
    ToggleCheckPaper(PaperId),
    /// 全选当前筛选结果中的所有文献。
    SelectAllVisible,
    /// 清空全部多选勾选。
    ClearChecked,
    /// 批量向已选文献追加单个标签。
    BulkAddTag(String),
    /// 批量将已选文献移入指定文件夹。
    BulkAddToFolder(String),
    /// 应用批量字段编辑草稿到全部已选文献。
    ApplyBulkEdit(BulkEditDraft),
    /// 打开已冻结目标的批量字段编辑。
    BeginPaperEdit { #[doc = "目标文献。"] ids: Vec<PaperId>, #[doc = "初始字段。"] field: BulkField },
    /// 预览冻结文献操作。
    ReviewPaperChange { #[doc = "目标文献。"] ids: Vec<PaperId>, #[doc = "改动。"] change: PaperBatchChange },
    /// 执行已经确认的批量操作。
    ApplyPaperChange { #[doc = "确认的文献。"] ids: Vec<PaperId>, #[doc = "确认的改动。"] change: PaperBatchChange },
    /// 请求对精确目标进行删除确认。
    RequestDeletePapers { #[doc = "目标文献。"] ids: Vec<PaperId>, #[doc = "是否永久删除。"] permanent: bool },
    /// 对已确认的冻结目标执行删除。
    ConfirmDeletePapers { #[doc = "确认的文献。"] ids: Vec<PaperId>, #[doc = "是否永久删除。"] permanent: bool },
    /// 同时创建目录并归入文献。
    CreatePaperFolder { #[doc = "文献。"] paper_id: PaperId, #[doc = "父目录。"] parent_id: String, #[doc = "新目录名称。"] name: String },
    /// 打开详情中点选的网页地址。
    OpenPaperWebLink(String),
    /// 展开文献附件时刷新该文献的本地状态。
    RefreshPaperAttachments(PaperId),
    /// 请求确认解除附件关联。
    RequestAttachmentRemove { #[doc = "文献。"] paper_id: PaperId, #[doc = "附件。"] attachment_id: String },
    /// 请求确认主 PDF 模板重命名。
    RequestPaperRename { #[doc = "文献。"] paper_id: PaperId, #[doc = "主 PDF。"] attachment_id: String },
    /// 确认前冻结已选文献的主 PDF。
    RequestBulkPdfRename(Vec<PaperId>),
    /// 重命名已确认且文件身份未变化的主 PDF。
    ConfirmPaperRename { #[doc = "冻结的主 PDF。"] sources: Vec<PdfRenameSource>, #[doc = "命名模板。"] template: String },
    /// 导出已选文献集合为指定格式并复制到剪贴板。
    BulkExport(ExportFormat),
    /// 请求确认删除指定文献；None 表示当前勾选集合。
    RequestDelete {
        /// 单条目标，或批量选择。
        paper_id: Option<PaperId>,
        /// 是否永久删除回收站条目。
        permanent: bool,
    },
    /// 批量软删除已选文献至回收站。
    BulkSoftDelete,
    /// 回收站内批量恢复已选文献。
    BulkRestore,
    /// 回收站内批量彻底永久删除已选文献。
    BulkPurge,
    /// 打开并扫描库内重复文献分组。
    OpenDedupe,
    /// 合并单个重复分组并软删除其余重复项。
    MergeDedupeGroup {
        /// 保留主条目 ID。
        keep_id: PaperId,
        /// 待并入并软删除的重复条目 ID 列表。
        dup_ids: Vec<PaperId>,
    },
    /// 一键合并全部查重分组。
    MergeAllDedupe,
    /// 打开并扫描全库作者变体分组。
    OpenAuthorMerge,
    /// 将多个作者变体统一合并为规范作者名。
    MergeAuthors {
        /// 待替换的作者变体列表。
        variants: Vec<String>,
        /// 目标规范作者名。
        canonical: String,
    },
    /// 重命名文件夹（同级名称唯一）。
    RenameFolder {
        /// 待编辑目录 ID。
        id: String,
        /// 新名称。
        name: String,
    },
    /// 打开标签管理弹窗。
    OpenTagManager,
    /// 重命名全库指定标签并迁移颜色记录。
    RenameTag {
        /// 原标签名。
        from: String,
        /// 新标签名。
        to: String,
    },
    /// 将多个源标签合并为一个目标标签。
    MergeTags {
        /// 待合并源标签列表。
        sources: Vec<String>,
        /// 目标标签名。
        target: String,
    },
    /// 修改指定标签颜色并持久化到 `tag_color_records`。
    SetTagColor {
        /// 标签名。
        tag: String,
        /// 十六进制 RGB 颜色值。
        color_hex: u32,
    },
    /// 删除全库中的指定标签及其颜色记录。
    DeleteTag(String),
    /// 添加两篇文献之间的双向 `related_ids` 互链。
    LinkRelatedPaper {
        /// 当前文献 ID。
        source_id: PaperId,
        /// 目标关联文献 ID。
        target_id: PaperId,
    },
    /// 解除两篇文献之间的双向 `related_ids` 互链。
    UnlinkRelatedPaper {
        /// 当前文献 ID。
        source_id: PaperId,
        /// 目标关联文献 ID。
        target_id: PaperId,
    },
    /// 复制单条通知记录详情到剪贴板。
    CopyIssue(String),
    /// 清空通知中心全部记录。
    ClearIssues,
    /// 将当前搜索表达式保存为命名智能检索（持久化 SQLite `saved_searches`）。
    SaveCurrentSearch {
        /// 智能检索名称。
        name: String,
        /// 查询表达式。
        query: String,
    },
    /// 删除指定已保存智能检索。
    DeleteSavedSearch(String),
    /// 按模板批量重命名选中含本地 PDF 的磁盘文件并同步 SQLite 附件路径。
    BulkRenamePdfs {
        /// 重命名模板（默认 `{author} - {year} - {title}`）。
        template: String,
    },
    /// 二次确认后清空当前 SQLite 文献库全部数据。
    ClearAllData,
}
