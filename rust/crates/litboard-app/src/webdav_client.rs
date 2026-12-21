//! 纯 Rust `ureq` 无损二进制 WebDAV 客户端与通用 HTTP 传输适配（支持取消令牌与本地桩重定向）。

use litboard_integrations::{HttpRequest, HttpResponse, HttpTransport, IntegrationError};
use litboard_net::{CancelToken, UrlPolicy, validate_url};
use litboard_sync::{SyncError, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport};
use std::collections::BTreeMap;
use std::io::Read;
use std::time::Duration;

/// 单次 WebDAV 响应最大读取字节数（256 MiB，覆盖大型 PDF 与快照 ZIP）。
pub const MAX_WEBDAV_BODY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_HTTP_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const BYTES_PER_SECOND_FLOOR: u64 = 256 * 1024;

/// 按载荷字节数计算动态读写超时：`max(30s, bytes / 256 KiB)`。
pub fn dynamic_webdav_timeout(body_bytes: usize) -> Duration {
    let secs = ((body_bytes as u64) / BYTES_PER_SECOND_FLOOR).max(30);
    Duration::from_secs(secs)
}

/// 基于纯 Rust `ureq` 的无损二进制 WebDAV 传输客户端（支持 256 MiB、动态超时与取消）。
pub struct WebDavClient {
    agent: ureq::Agent,
    cancel: Option<CancelToken>,
}

impl Default for WebDavClient {
    fn default() -> Self {
        Self::new(None)
    }
}

impl WebDavClient {
    /// 构建带分段读写超时与可选取消令牌的 `ureq` WebDAV 客户端。
    pub fn new(cancel: Option<CancelToken>) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .timeout_write(Duration::from_secs(30))
            .build();
        Self { agent, cancel }
    }
}

impl WebDavTransport for WebDavClient {
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        if self.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(SyncError::Transport("已取消同步请求".into()));
        }
        validate_url(&request.url, UrlPolicy::HttpsOrLocalhost)
            .map_err(|e| SyncError::Transport(format!("WebDAV URL 校验未通过：{e}")))?;
        let timeout = if request.method == WebDavMethod::Get {
            dynamic_webdav_timeout(MAX_WEBDAV_BODY_BYTES as usize)
        } else {
            dynamic_webdav_timeout(request.body.len())
        };
        let mut req = self.agent.request(webdav_method_str(request.method), &request.url).timeout(timeout);
        for (k, v) in &request.headers {
            req = req.set(k, v);
        }
        let outcome = if request.body.is_empty() { req.call() } else { req.send_bytes(&request.body) };
        let resp = match outcome {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(SyncError::Transport(format!("WebDAV 网络错误：{t}")));
            }
        };
        if self.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(SyncError::Transport("已取消同步请求".into()));
        }
        read_ureq_webdav_response(resp)
    }
}

/// 读取 `ureq::Response` 状态码、响应头与原始无损二进制响应体（上限 256 MiB）。
fn read_ureq_webdav_response(resp: ureq::Response) -> Result<WebDavResponse, SyncError> {
    let status = resp.status();
    let headers = collect_headers(&resp);
    let mut body = Vec::new();
    resp.into_reader()
        .take(MAX_WEBDAV_BODY_BYTES)
        .read_to_end(&mut body)
        .map_err(|e| SyncError::Transport(format!("读取响应字节失败：{e}")))?;
    Ok(WebDavResponse { status, headers, body })
}

/// 提取 `ureq::Response` 全部响应头（键统一小写）。
fn collect_headers(resp: &ureq::Response) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for name in resp.headers_names() {
        if let Some(val) = resp.header(&name) {
            map.insert(name.to_ascii_lowercase(), val.to_owned());
        }
    }
    map
}

/// 将 `WebDavMethod` 映射为标准 WebDAV HTTP 动词字符串。
fn webdav_method_str(m: WebDavMethod) -> &'static str {
    match m {
        WebDavMethod::Get => "GET",
        WebDavMethod::Put => "PUT",
        WebDavMethod::Head => "HEAD",
        WebDavMethod::Propfind => "PROPFIND",
        WebDavMethod::Mkcol => "MKCOL",
        WebDavMethod::Copy => "COPY",
        WebDavMethod::Move => "MOVE",
        WebDavMethod::Delete => "DELETE",
    }
}

/// 基于 `ureq` 的通用 `HttpTransport`（供翻译、期刊分区、检索探测与摘要回填复用）。
pub struct UreqHttpTransport {
    agent: ureq::Agent,
    cancel: Option<CancelToken>,
    url_rewrites: Vec<(String, String)>,
}

impl UreqHttpTransport {
    /// 构造通用 HTTP 客户端，支持超时、取消令牌与测试用基址重定向表。
    pub fn new(cancel: Option<CancelToken>, url_rewrites: Vec<(String, String)>) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout(Duration::from_secs(15))
            .build();
        Self { agent, cancel, url_rewrites }
    }

    /// 按重定向前缀映射目标 URL（生产为空表直连，测试可指向 `127.0.0.1` 桩）。
    fn rewrite_url(&self, raw: &str) -> String {
        for (from, to) in &self.url_rewrites {
            if let Some(rest) = raw.strip_prefix(from.as_str()) {
                return format!("{}{}", to.trim_end_matches('/'), rest);
            }
        }
        raw.to_owned()
    }
}

impl HttpTransport for UreqHttpTransport {
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, IntegrationError> {
        if self.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(IntegrationError::Http("请求已取消".into()));
        }
        let target_url = self.rewrite_url(&request.url);
        validate_url(&target_url, UrlPolicy::HttpsOrLocalhost)
            .map_err(|e| IntegrationError::Http(format!("URL 安全校验未通过：{e}")))?;
        let mut req = self.agent.request(&request.method, &target_url);
        for (k, v) in &request.headers { req = req.set(k, v); }
        let outcome = if request.body.is_empty() { req.call() } else { req.send_bytes(&request.body) };
        let resp = match outcome {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => return Err(IntegrationError::Http(format!("HTTP 传输错误：{t}"))),
        };
        let (status, headers, mut body) = (resp.status(), collect_headers(&resp), Vec::new());
        resp.into_reader().take(MAX_HTTP_RESPONSE_BYTES).read_to_end(&mut body)
            .map_err(|e| IntegrationError::Http(format!("读取响应失败：{e}")))?;
        Ok(HttpResponse { status, headers, body })
    }
}
