//! LitBoard 外部集成适配：Zotero 迁移合并、划词翻译、期刊分区与 Word 引文桥接协议。

#![forbid(unsafe_code)]

pub mod base64;
pub mod journal;
pub mod translation;
pub mod word;
pub mod word_refresh;
pub mod word_types;
pub mod zotero;
pub mod zotero_cloud;
pub mod zotero_merge;

use std::collections::BTreeMap;
use std::fmt;

pub use journal::{JournalQuery, JournalRankProvider, JournalRankService, has_journal_rank_data};
pub use translation::{
    TargetLang, TranslationProvider, TranslationRequest, TranslationResult, TranslationService,
    normalize_text_for_translation, split_translation_chunks,
};
pub use word::{
    BibliographyFieldPayload, CitationFieldPayload, CitationItemPayload, WORD_PROTOCOL_VERSION,
    WordCommand, WordWireResponse, convert_zotero_field_code, decode_wire_response,
    encode_wire_request, format_bibliography_field_code, format_citation_field_code,
    parse_bibliography_field_code, parse_citation_field_code,
};
pub use word_refresh::{
    CitationStyleKind, DocumentFieldSnapshot, FieldRefreshOutcome, WordBridgeTransport,
    WordRefreshReport, generate_bibliography_entries, refresh_document_citations,
};
pub use zotero::{
    ExtractedPdf, ZoteroCloudMigrationReport, ZoteroImportBatch, ZoteroRawAnnotation,
    ZoteroRawAttachment, ZoteroRawItem, ZoteroRawNote, extract_first_pdf_from_zip,
    migrate_zotero_cloud_attachments, read_zotero_sqlite, read_zotero_sqlite_with_report,
    ZoteroIssue, ZoteroReadOutcome,
};
pub use zotero_merge::{
    ZoteroItemFailure, ZoteroMergeOutcome, ZoteroMergeStats, merge_zotero_into_workspace,
};

/// 集成模块统一错误类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntegrationError {
    /// 参数、配置或凭据缺失/非法。
    InvalidInput(String),
    /// 远端 HTTP 请求或协议失败。
    Http(String),
    /// 数据库读取失败。
    Database(String),
    /// JSON、XML 或压缩包解码失败。
    Decode(String),
    /// Word 桥接协议或执行失败。
    WordBridge(String),
}

impl fmt::Display for IntegrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "无效输入：{msg}"),
            Self::Http(msg) => write!(f, "HTTP 请求失败：{msg}"),
            Self::Database(msg) => write!(f, "数据库错误：{msg}"),
            Self::Decode(msg) => write!(f, "解码失败：{msg}"),
            Self::WordBridge(msg) => write!(f, "Word 桥接错误：{msg}"),
        }
    }
}

impl std::error::Error for IntegrationError {}

/// 通用 HTTP 请求描述符（供阶段 4 `litboard-net` 实现挂接）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// HTTP 方法（`GET` / `POST` 等）。
    pub method: String,
    /// 请求 URL。
    pub url: String,
    /// 请求头。
    pub headers: BTreeMap<String, String>,
    /// 请求体字节。
    pub body: Vec<u8>,
}

/// 通用 HTTP 响应描述符。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP 状态码。
    pub status: u16,
    /// 响应头。
    pub headers: BTreeMap<String, String>,
    /// 响应体字节。
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// 判断是否为 2xx 成功状态。
    pub const fn is_success(&self) -> bool {
        self.status >= 200 && self.status < 300
    }

    /// 按 UTF-8 解码响应体文本。
    pub fn text(&self) -> Result<&str, IntegrationError> {
        std::str::from_utf8(&self.body)
            .map_err(|e| IntegrationError::Decode(format!("响应非有效 UTF-8：{e}")))
    }
}

/// 外部网络传输抽象 trait，所有集成服务通过此 trait 发起请求。
pub trait HttpTransport {
    /// 发送单次 HTTP 请求并返回响应。
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, IntegrationError>;
}
