//! 调研库与图分析模块的统一错误类型。

use std::fmt;

/// 调研库存储、发现与抓取解析的统一错误枚举。
#[derive(Debug)]
pub enum ResearchError {
    /// SQLite 存储或迁移错误。
    Sqlite(rusqlite::Error),
    /// 文件系统目录创建或读写错误。
    Io(std::io::Error),
    /// JSON 序列化或解析错误。
    Json(serde_json::Error),
    /// 参数或数据形态非法。
    InvalidInput(String),
    /// 网页抓取越域、上游 errors[] 或返回空正文。
    WebFetchBlocked(String),
    /// 中文来源需要人工继续或请求超时。
    ChineseSource {
        /// 可供界面与工具识别的状态。
        kind: crate::chinese_page::ChineseIssue,
        /// 脱敏操作提示。
        message: String,
    },
}

impl fmt::Display for ResearchError {
    /// 展示调研错误与已脱敏的来源提示。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(e) => write!(f, "调研库 SQLite 错误：{e}"),
            Self::Io(e) => write!(f, "调研库文件 IO 错误：{e}"),
            Self::Json(e) => write!(f, "调研库 JSON 错误：{e}"),
            Self::InvalidInput(msg) => write!(f, "调研库参数错误：{msg}"),
            Self::WebFetchBlocked(msg) => write!(f, "网页抓取受限或失败：{msg}"),
            Self::ChineseSource { message, .. } => f.write_str(message),
        }
    }
}

impl std::error::Error for ResearchError {}

impl From<rusqlite::Error> for ResearchError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sqlite(value)
    }
}

impl From<std::io::Error> for ResearchError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<serde_json::Error> for ResearchError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}
