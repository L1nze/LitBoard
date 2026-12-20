//! HTTP 请求、响应与流式 SSE 数据结构定义。

use std::collections::HashMap;

/// HTTP 请求方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    /// GET 请求。
    Get,
    /// POST 请求。
    Post,
    /// PUT 请求。
    Put,
    /// DELETE 请求。
    Delete,
    /// HEAD 请求。
    Head,
}

/// 标准化 HTTP 请求载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// 请求方法。
    pub method: HttpMethod,
    /// 目标完整 URL。
    pub url: String,
    /// 请求头映射。
    pub headers: HashMap<String, String>,
    /// 可选请求体字节。
    pub body: Option<Vec<u8>>,
    /// 单次请求超时（毫秒，0 表示由客户端默认决定）。
    pub timeout_ms: u64,
}

impl HttpRequest {
    /// 构造 GET 请求。
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Get,
            url: url.into(),
            headers: HashMap::new(),
            body: None,
            timeout_ms: 0,
        }
    }

    /// 构造 JSON POST 请求。
    pub fn post_json(url: impl Into<String>, body: impl Into<String>) -> Self {
        let mut headers = HashMap::new();
        headers.insert("Content-Type".to_string(), "application/json".to_string());
        Self {
            method: HttpMethod::Post,
            url: url.into(),
            headers,
            body: Some(body.into().into_bytes()),
            timeout_ms: 0,
        }
    }
}

/// 标准化 HTTP 响应对象。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP 状态码。
    pub status: u16,
    /// 响应头映射（大小写无关查询）。
    pub headers: HashMap<String, String>,
    /// 完整响应体字节。
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// 判断状态码是否属于 2xx 成功范围。
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// 按大小写无关方式读取响应头。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// 将响应正文解码为 UTF-8 文本。
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// 流式 SSE 响应抽象，支持按行读取增量事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseStream {
    /// HTTP 状态码。
    pub status: u16,
    /// 响应头映射。
    pub headers: HashMap<String, String>,
    /// 按序到达的 SSE 文本行。
    pub lines: Vec<String>,
}

/// 流式 SSE 实时逐行读取的响应元信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseStreamMeta {
    /// HTTP 状态码。
    pub status: u16,
    /// 响应头映射。
    pub headers: HashMap<String, String>,
}
