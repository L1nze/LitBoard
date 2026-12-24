//! LitBoard 本地只读 MCP stdio JSON-RPC 2.0 服务：文献分页检索、详情、全文续读与 BibTeX 导出。

#![forbid(unsafe_code)]

pub mod bibtex;
pub mod budget;
pub mod catalog;
mod fulltext;
mod fulltext_page;
pub mod reading;
pub mod rpc;
pub mod store;
mod tool_schema;

use std::fmt;

pub use bibtex::{export_bibtex, paper_to_bibtex};
pub use budget::{MAX_RESPONSE_BYTES, fits_response, slice_utf16, utf16_len};
pub use catalog::{get_paper, search_papers};
pub use reading::{read_paper_pages, search_fulltext};
pub use rpc::{MCP_PROTOCOL_VERSION, McpServer, serve_stdio, tool_definitions};
pub use store::{McpLibraryStore, MemoryLibraryStore, SqliteLibraryStore};

/// MCP 服务统一错误类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpError {
    /// 参数非法或越界。
    InvalidParams(String),
    /// 未知工具名称。
    UnknownTool(String),
    /// 数据库或底层存储读取失败。
    Storage(String),
    /// 响应超出 MCP 字节预算。
    BudgetExceeded(String),
}

impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidParams(msg) => write!(f, "参数错误：{msg}"),
            Self::UnknownTool(name) => write!(f, "未知工具：{name}"),
            Self::Storage(msg) => write!(f, "存储读取错误：{msg}"),
            Self::BudgetExceeded(msg) => write!(f, "超出响应预算：{msg}"),
        }
    }
}

impl std::error::Error for McpError {}
