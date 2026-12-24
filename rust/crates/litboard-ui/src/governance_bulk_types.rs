//! 冻结的文献批量操作、可编辑字段和确认预览。

use litboard_types::PaperId;
use std::collections::BTreeMap;

/// 确认改名前冻结的主 PDF 身份和内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfRenameSource {
    /// 文献 ID。
    pub paper_id: PaperId,
    /// 附件 ID。
    pub attachment_id: String,
    /// 提示文案中的文件名。
    pub name: String,
    /// 打开确认窗口时的源路径。
    pub path: String,
    /// 文件内容指纹。
    pub digest: String,
}

/// 批量编辑可选字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum BulkField {
    /// 阅读状态。
    #[default]
    Status,
    /// 星级评分。
    Rating,
    /// 标题。
    Title,
    /// 作者。
    Authors,
    /// 期刊或会议。
    Venue,
    /// 出版年份。
    Year,
    /// DOI。
    Doi,
    /// 摘要。
    Abstract,
    /// 语种。
    Language,
    /// 替换完整标签组。
    Tags,
    /// 追加标签。
    AddTags,
    /// 移除指定标签。
    RemoveTags,
}

impl BulkField {
    /// 批量编辑字段显示顺序。
    pub(crate) const ALL: [Self; 12] = [
        Self::Status, Self::Rating, Self::Title, Self::Authors, Self::Venue, Self::Year,
        Self::Doi, Self::Abstract, Self::Language, Self::Tags, Self::AddTags, Self::RemoveTags,
    ];

    /// 返回字段的显示名称。
    pub fn label(self) -> &'static str {
        self.localized_label(crate::UiLanguage::ZhCn)
    }

    /// 按界面语言显示字段名。
    pub fn localized_label(self, lang: crate::UiLanguage) -> &'static str {
        match self {
            Self::Status => crate::research_view::t(lang, "阅读状态", "Reading status"),
            Self::Rating => crate::research_view::t(lang, "评分", "Rating"),
            Self::Title => crate::research_view::t(lang, "标题", "Title"),
            Self::Authors => crate::research_view::t(lang, "作者", "Authors"),
            Self::Venue => crate::research_view::t(lang, "期刊 / 会议", "Venue"),
            Self::Year => crate::research_view::t(lang, "年份", "Year"),
            Self::Doi => "DOI",
            Self::Abstract => crate::research_view::t(lang, "摘要", "Abstract"),
            Self::Language => crate::research_view::t(lang, "语言", "Language"),
            Self::Tags => crate::research_view::t(lang, "整组替换标签", "Replace tags"),
            Self::AddTags => crate::research_view::t(lang, "追加标签", "Add tags"),
            Self::RemoveTags => crate::research_view::t(lang, "移除标签", "Remove tags"),
        }
    }
}

/// 字段缺席表示保留，空字符串表示明确清空。
pub type PaperFieldEdits = BTreeMap<BulkField, String>;

/// 确认后使用冻结目标执行的操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaperBatchChange {
    /// 修改一个或多个字段。
    Edit(PaperFieldEdits),
    /// 将目标加入目录或从目录中移出。
    Folder {
        /// 目录 ID。
        id: String,
        /// 是否加入。
        add: bool,
    },
    /// 恢复回收站条目。
    Restore,
    /// 补全指定文献，或跳过台账重新查询。
    Enrich {
        /// 是否跳过重查间隔。
        force: bool,
    },
    /// 强制重查全库待补文献。
    ForceAllEnrich,
}

/// 待确认的冻结文献操作及预览。
#[derive(Debug, Clone)]
pub struct PaperBatchReview {
    /// 冻结的文献 ID 列表。
    pub ids: Vec<PaperId>,
    /// 确认后要执行的操作。
    pub change: PaperBatchChange,
    /// 确认提示和预计影响范围。
    pub summary: String,
    /// 所编辑字段的当前值分布。
    pub distribution: Vec<String>,
    /// 是否允许确认提交。
    pub can_apply: bool,
}

/// 批量字段编辑草稿。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BulkEditDraft {
    /// 目标阅读状态（空串表示不修改，支持 `unread` / `reading`）。
    pub status: String,
    /// 目标年份字符串（空串且未勾选清空表示不修改）。
    pub year: String,
    /// 是否显式清空年份。
    pub clear_year: bool,
    /// 目标期刊或会议名（空串且未勾选清空表示不修改）。
    pub venue: String,
    /// 是否显式清空期刊。
    pub clear_venue: bool,
    /// 目标评分（`None` 表示不修改，`Some(0..=5)` 覆盖评分）。
    pub rating: Option<u8>,
    /// 批量追加的标签（逗号分隔）。
    pub add_tags: String,
    /// 批量移除的标签（逗号分隔）。
    pub remove_tags: String,
}
