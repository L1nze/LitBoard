//! 轻量级 HTTP/1.1 请求解析与响应写出（零重型外部依赖，仅用于本机回环桥接服务）。

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;

/// 解析后的 HTTP 请求。
#[derive(Debug, Clone)]
pub struct ParsedHttpRequest {
    /// HTTP 方法（大写）。
    pub method: String,
    /// 不含查询串的请求路径。
    pub path: String,
    /// 解析后的查询参数。
    pub query: BTreeMap<String, String>,
    /// 小写键名的请求头集合。
    pub headers: BTreeMap<String, String>,
    /// 原始请求体字节。
    pub body: Vec<u8>,
}

/// HTTP 解析错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpParseError {
    /// 客户端在发送完整请求前关闭连接。
    Closed,
    /// 请求行或请求头格式非法。
    BadRequest(String),
    /// 请求体超过允许上限（映射为 413）。
    PayloadTooLarge,
}

/// 从 `TcpStream` 读取并解析单条 HTTP/1.1 请求。
pub fn read_http_request(
    stream: &TcpStream,
    max_body_bytes: usize,
) -> Result<ParsedHttpRequest, HttpParseError> {
    let mut reader = BufReader::new(stream);
    let mut req_line = String::new();
    let n = reader.read_line(&mut req_line).map_err(|_| HttpParseError::Closed)?;
    if n == 0 {
        return Err(HttpParseError::Closed);
    }
    let (method, path, query) = parse_request_line(&req_line)?;
    let headers = read_headers(&mut reader)?;
    if headers.contains_key("transfer-encoding") {
        return Err(HttpParseError::BadRequest("不支持 Transfer-Encoding".into()));
    }
    let content_len = match headers.get("content-length") {
        None => 0,
        Some(raw) => raw
            .trim()
            .parse::<usize>()
            .map_err(|_| HttpParseError::BadRequest("Content-Length 无效".into()))?,
    };
    if content_len > max_body_bytes {
        return Err(HttpParseError::PayloadTooLarge);
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|e| HttpParseError::BadRequest(format!("读取请求体失败：{e}")))?;
    }
    Ok(ParsedHttpRequest { method, path, query, headers, body })
}

/// 解析请求行 `<METHOD> <PATH[?QUERY]> HTTP/1.x`。
fn parse_request_line(
    line: &str,
) -> Result<(String, String, BTreeMap<String, String>), HttpParseError> {
    let mut parts = line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| HttpParseError::BadRequest("缺少请求方法".into()))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or_else(|| HttpParseError::BadRequest("缺少请求路径".into()))?;
    let (path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    Ok((method, path.to_owned(), parse_query_string(raw_query)))
}

/// 逐行读取请求头直至空行。
fn read_headers<R: BufRead>(reader: &mut R) -> Result<BTreeMap<String, String>, HttpParseError> {
    let mut headers = BTreeMap::new();
    for _ in 0..128 {
        let mut line = String::new();
        let n = reader.read_line(&mut line).map_err(|e| HttpParseError::BadRequest(e.to_string()))?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        let Some((name, val)) = trimmed.split_once(':') else {
            return Err(HttpParseError::BadRequest("请求头格式无效".into()));
        };
        headers.insert(name.trim().to_ascii_lowercase(), val.trim().to_owned());
    }
    Ok(headers)
}

/// 解析 `a=1&b=2` 形式的查询参数并解码百分号与 `+`。
pub fn parse_query_string(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in raw.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(url_decode(k), url_decode(v));
    }
    map
}

/// 解码查询字符串中的百分号转义与 `+` 空格。
fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    out.push((h << 4) | l);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 写出带安全 CORS 头与精确 `Content-Length` 的 HTTP/1.1 JSON 响应。
pub fn write_json_response(
    stream: &mut TcpStream,
    status: u16,
    body: &[u8],
    cors_origin: Option<&str>,
) -> io::Result<()> {
    let reason = status_reason(status);
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         Vary: Origin\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type, Authorization, X-LitBoard-Token\r\n",
        body.len()
    );
    if let Some(origin) = cors_origin {
        head.push_str(&format!("Access-Control-Allow-Origin: {origin}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

const fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        _ => "Internal Server Error",
    }
}
