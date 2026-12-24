//! 引用弹窗和 Word 共用的 CSL 样式选项及动作。

use litboard_types::PaperId;

/// 内置格式和用户保存的自定义样式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WordStyleOption {
    #[doc = "APA 第 7 版。"] #[default] Apa7,
    #[doc = "GB/T 7714 顺序编码。"] Gbt7714,
    #[doc = "GB/T 7714 著者出版年。"] Gbt7714AuthorDate,
    #[doc = "MLA 第 9 版。"] Mla9,
    #[doc = "IEEE。"] Ieee,
    #[doc = "Elsevier 编号含标题。"] ElsevierTitles,
    #[doc = "Elsevier Vancouver。"] ElsevierVancouver,
    #[doc = "Nature。"] Nature,
    #[doc = "Vancouver。"] Vancouver,
    #[doc = "Chicago 著者出版年。"] ChicagoAuthorDate,
    #[doc = "Chicago 注释文献表。"] ChicagoNotes,
    #[doc = "导入或下载的独立 CSL。"] CustomCsl,
}

impl WordStyleOption {
    /// 按原版顺序列出样式。
    pub const ALL: [Self; 12] = [Self::Gbt7714, Self::Gbt7714AuthorDate, Self::Apa7,
        Self::ElsevierTitles, Self::ElsevierVancouver, Self::Mla9, Self::Nature,
        Self::Ieee, Self::Vancouver, Self::ChicagoAuthorDate, Self::ChicagoNotes, Self::CustomCsl];

    /// 返回官方标识与显示名称。
    const fn presentation(self) -> (&'static str, &'static str) {
        match self {
            Self::Gbt7714 => ("china-national-standard-gb-t-7714-2015-numeric", "GB/T 7714 顺序编码（国自然）"),
            Self::Gbt7714AuthorDate => ("china-national-standard-gb-t-7714-2015-author-date", "GB/T 7714 著者-出版年"),
            Self::Apa7 => ("apa", "APA 7th"),
            Self::ElsevierTitles => ("elsevier-with-titles", "Elsevier（编号含标题）"),
            Self::ElsevierVancouver => ("elsevier-vancouver", "Elsevier Vancouver 编码"),
            Self::Mla9 => ("modern-language-association", "MLA 9th"),
            Self::Nature => ("nature", "Nature"),
            Self::Ieee => ("ieee", "IEEE"),
            Self::Vancouver => ("vancouver", "Vancouver"),
            Self::ChicagoAuthorDate => ("chicago-author-date", "Chicago 著者-出版年"),
            Self::ChicagoNotes => ("chicago-notes-bibliography", "Chicago 注释-文献表"),
            Self::CustomCsl => ("", "自定义 CSL"),
        }
    }

    /// 返回样式名称。
    pub const fn label(self) -> &'static str { self.presentation().1 }

    /// 返回内置样式的完整标识。
    pub const fn id(self) -> &'static str { self.presentation().0 }

    /// 兼容旧版短标识。
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "gbt7714" => Some(Self::Gbt7714),
            "mla" => Some(Self::Mla9),
            "" => None,
            id => Self::ALL.into_iter().find(|style| style.id() == id),
        }
    }
}

/// 接收样式选择的入口。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CslTarget {
    #[doc = "引用弹窗的全局样式。"] Citation,
    #[doc = "Word 文档的样式或全局默认值。"] Word,
}

/// 样式与预览操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CslAction {
    #[doc = "选择并保存已有样式。"] Select(String),
    #[doc = "打开原生本地样式选择框。"] Import,
    #[doc = "导入用户选中的本地样式。"] FilePicked(String),
    #[doc = "按样式 ID 获取官方 CSL。"] Fetch(String),
    #[doc = "计算当前文献预览。"] Preview,
    #[doc = "复制当前文献的 CSL 书目条目。"] Copy(PaperId),
}

/// 引用弹窗的样式和预览状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitationPreviewView {
    #[doc = "产生当前预览的文献。"] pub paper_id: Option<PaperId>,
    #[doc = "当前样式键。"] pub style_key: String,
    #[doc = "按当前样式排版的书目文本。"] pub bibliography: String,
    #[doc = "渲染或样式源提示。"] pub status: String,
    #[doc = "在线样式 ID 草稿。"] pub online_id: String,
}

impl Default for CitationPreviewView {
    /// 初始化全局引用样式及空预览。
    fn default() -> Self {
        Self {
            paper_id: None, style_key: WordStyleOption::Gbt7714.id().into(),
            bibliography: String::new(), status: String::new(), online_id: String::new(),
        }
    }
}
