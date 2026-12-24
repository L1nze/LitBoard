//! WebDAV 请求、响应、配置与传输层 trait 抽象（便于合流后挂接 `litboard-net`）。

use crate::SyncError;
use crate::envelope::SyncEnvelope;
use crate::pacer::PacingProfile;
use std::collections::BTreeMap;

/// WebDAV HTTP 动词。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebDavMethod {
    /// 读取对象。
    Get,
    /// 写入对象。
    Put,
    /// 探测对象元信息。
    Head,
    /// 列出目录属性。
    Propfind,
    /// 创建目录集合。
    Mkcol,
    /// 服务端复制对象。
    Copy,
    /// 服务端移动对象。
    Move,
    /// 删除对象。
    Delete,
}

/// WebDAV 请求描述符。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebDavRequest {
    /// HTTP 动词。
    pub method: WebDavMethod,
    /// 目标绝对 URL。
    pub url: String,
    /// 请求头集合。
    pub headers: BTreeMap<String, String>,
    /// 可选请求体字节。
    pub body: Vec<u8>,
}

/// WebDAV 响应描述符。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebDavResponse {
    /// HTTP 状态码。
    pub status: u16,
    /// 响应头集合（忽略大小写读取）。
    pub headers: BTreeMap<String, String>,
    /// 响应体字节。
    pub body: Vec<u8>,
}

impl WebDavResponse {
    /// 判断状态码是否处于 2xx 成功区间。
    pub const fn is_success(&self) -> bool {
        self.status >= 200 && self.status < 300
    }

    /// 忽略大小写查找响应头值。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// 将响应体按 UTF-8 解码为字符串。
    pub fn text(&self) -> Result<&str, SyncError> {
        std::str::from_utf8(&self.body)
            .map_err(|e| SyncError::InvalidPayload(format!("响应体不是有效 UTF-8：{e}")))
    }
}

/// WebDAV 传输层抽象 trait。
pub trait WebDavTransport {
    /// 执行单次 WebDAV 请求。
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError>;
}

/// WebDAV 远端同步目录配置。
#[derive(Debug, Clone)]
pub struct WebDavOptions {
    /// 同步根目录 URL。
    pub folder_url: String,
    /// 远端库文件 URL（`.../litboard-library.json`）。
    pub file_url: String,
    /// 远端附件根目录 URL（`.../attachments`）。
    pub attachments_url: String,
    /// 认证等公共请求头。
    pub headers: BTreeMap<String, String>,
    /// 节流档位（决定是否带坚果云分页头 `Range: rows=...`）。
    pub pacing: PacingProfile,
}

/// 远端库读取状态。
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteLibraryState {
    /// 旧版未提供的集合不代表被删除。
    pub omitted: Vec<String>,
    /// 远端文件是否存在。
    pub exists: bool,
    /// 路径冲突标记（409）。
    pub path_conflict: bool,
    /// 远端解析后的信封（不存在时为空库）。
    pub envelope: SyncEnvelope,
    /// 响应 ETag（若服务端提供）。
    pub etag: Option<String>,
    /// 内容哈希。
    pub remote_hash: String,
}
