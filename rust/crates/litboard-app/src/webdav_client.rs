//! 基于系统 `curl` 的 HTTPS WebDAV 传输客户端实现（凭据经 stdin 传入，避免命令行泄露）。

use litboard_net::{UrlPolicy, validate_url};
use litboard_sync::{SyncError, WebDavMethod, WebDavRequest, WebDavResponse, WebDavTransport};
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};

/// 通过系统 `curl` 实现的真实 HTTPS WebDAV 传输客户端。
pub struct WebDavClient {
    timeout_secs: u64,
}

impl Default for WebDavClient {
    fn default() -> Self {
        Self { timeout_secs: 25 }
    }
}

impl WebDavTransport for WebDavClient {
    fn execute(&mut self, request: WebDavRequest) -> Result<WebDavResponse, SyncError> {
        validate_url(&request.url, UrlPolicy::HttpsOrLocalhost)
            .map_err(|e| SyncError::Transport(format!("WebDAV URL 校验未通过：{e}")))?;
        let config = build_curl_config(&request, self.timeout_secs);
        let mut cmd = Command::new("curl");
        cmd.args(["-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if !request.body.is_empty() {
            cmd.args(["--data-binary", &String::from_utf8_lossy(&request.body)]);
        }
        let mut child = cmd.spawn().map_err(|e| SyncError::Transport(format!("启动 curl 失败：{e}")))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(config.as_bytes());
        }
        let output = child.wait_with_output().map_err(|e| SyncError::Transport(format!("WebDAV 请求失败：{e}")))?;
        if !output.status.success() && output.stdout.is_empty() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(SyncError::Transport(format!("网络请求失败：{}", err.trim())));
        }
        parse_http_raw_response(&output.stdout)
    }
}

/// 组装传给 `curl -K -` 的配置文本（避免认证头出现在进程命令行参数中）。
fn build_curl_config(request: &WebDavRequest, timeout_secs: u64) -> String {
    let method = webdav_method_str(request.method);
    let mut cfg = format!(
        "request = \"{method}\"\nurl = \"{}\"\nsilent\nshow-error\ninclude\nconnect-timeout = 10\nmax-time = {timeout_secs}\n",
        escape_curl_str(&request.url)
    );
    for (k, v) in &request.headers {
        cfg.push_str(&format!("header = \"{}: {}\"\n", escape_curl_str(k), escape_curl_str(v)));
    }
    cfg
}

/// 将 `WebDavMethod` 转换为 HTTP 动词字符串。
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

/// 转义 curl 配置文件中的双引号与反斜杠。
fn escape_curl_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 解析 `curl --include` 输出的状态行、响应头与正文。
fn parse_http_raw_response(raw: &[u8]) -> Result<WebDavResponse, SyncError> {
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|p| (p, 4))
        .or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|p| (p, 2)));
    let Some((head_end, skip)) = sep else {
        return Err(SyncError::Transport("无法解析 WebDAV HTTP 响应头".into()));
    };
    let head = String::from_utf8_lossy(&raw[..head_end]);
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or("");
    let status = status_line.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| SyncError::Transport(format!("无效状态行：{status_line}")))?;
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    Ok(WebDavResponse { status, headers, body: raw[head_end + skip..].to_vec() })
}
