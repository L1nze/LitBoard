//! 定义设置中可保存的标签页位置和标题格式。

use serde::{Deserialize, Serialize};

/// 新建文献库标签的位置。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NewLibraryTabLocation {
    /// 沿用焦点所在文献库标签的位置。
    #[default]
    LastLocation,
    /// 打开全部文献。
    AllLibrary,
}

/// 阅读标签显示顺序。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TabTitleFormat {
    /// 标题、作者、年份。
    #[default]
    TitleAuthorYear,
    /// 作者、年份、标题。
    AuthorYearTitle,
    /// 附件文件名。
    Filename,
}
