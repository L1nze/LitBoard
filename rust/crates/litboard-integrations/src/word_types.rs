//! Word 引文桥接协议载荷、命令与响应帧类型定义。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Word 桥接行协议版本号（对齐 `electron/word-bridge.js` `PROTOCOL_VERSION = 3`）。
pub const WORD_PROTOCOL_VERSION: u16 = 3;

/// `LitBoard.Citation.1` 引文域中的单条引用项。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CitationItemPayload {
    /// 对应 LitBoard 文献 ID。
    #[serde(default)]
    pub paper_id: String,
    /// 可选页码或定位符。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub locator: String,
    /// 定位标签（如 `page` / `chapter`）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// 引文前缀。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// 引文后缀。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
    /// 是否省略作者名。
    #[serde(default)]
    pub suppress_author: bool,
    /// 可选嵌入 CSL 条目快照（兼容 Zotero 转换与脱机展示）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csl_item: Option<Value>,
}

/// `ADDIN LitBoard.Citation.1 "<json>"` 域指令载荷。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CitationFieldPayload {
    /// 载荷格式版本（恒为 1）。
    pub version: u16,
    /// 若由 Zotero 转换而来，保留原引文 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zotero_citation_id: Option<String>,
    /// 本引文簇包含的文献项列表。
    #[serde(default)]
    pub items: Vec<CitationItemPayload>,
}

/// `ADDIN LitBoard.Bibliography.1 "<b64-json>"` 参考文献域载荷。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BibliographyFieldPayload {
    /// 载荷格式版本（恒为 1）。
    pub version: u16,
    /// 参考文献条目文本列表。
    #[serde(default)]
    pub entries: Vec<String>,
}

/// `word/wordbridge.js` 支持的命令集合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WordCommand {
    /// 探测 Word 运行状态。
    Ping,
    /// 查询 Word 版本与已打开文档列表。
    Info,
    /// 读取指定文档中的所有 LitBoard 引文域。
    Fields {
        /// 文档路径或名称。
        document_id: String,
    },
    /// 在光标处插入引文域。
    Insert {
        /// 引文域 JSON 载荷文本。
        payload_json: String,
        /// 渲染文本或 RTF 文档。
        rendered_text: String,
    },
    /// 批量更新文档内引文域与参考文献表。
    Apply {
        /// 目标文档标识。
        document_id: String,
        /// 逐域渲染结果（与 `codes` 对齐）。
        results: Vec<String>,
        /// 参考文献条目列表。
        bibliography: Vec<String>,
        /// 刷新后的域载荷 JSON 列表。
        codes: Vec<String>,
        /// 排版格式参数串（如 `plain,...` 或 `rtf,...`）。
        format_spec: String,
    },
    /// 单独更新参考文献表。
    Bib {
        /// 参考文献条目列表。
        entries: Vec<String>,
        /// 排版格式参数串。
        format_spec: String,
    },
    /// 解除文档中所有受管引文域。
    Unlink {
        /// 目标文档标识。
        document_id: String,
    },
}

/// 解码后的 Word 桥接响应帧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordWireResponse {
    /// 执行是否成功。
    pub ok: bool,
    /// 请求 ID（legacy 响应为空）。
    pub request_id: String,
    /// 会话 ID（legacy 响应为空）。
    pub session_id: String,
    /// 成功时的载荷文本。
    pub result: String,
    /// 失败时的错误消息。
    pub error: String,
    /// 是否来自旧版 `OK|...` / `ERR|...` 响应格式。
    pub legacy: bool,
}
