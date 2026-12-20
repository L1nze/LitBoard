//! `LiveHttpClient` 底层辅助：重定向跨源头剥离、响应头收集与可取消分片/逐行读取。

use crate::cancel::{CancelToken, Clock, TimeoutGuard};
use crate::error::NetError;
use crate::types::{HttpMethod, HttpRequest};
use crate::url::{ParsedUrl, parse_url, resolve_redirect};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Read};

/// 将 `HttpMethod` 映射为标准 HTTP 动词串。
pub(crate) fn method_str(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Delete => "DELETE",
        HttpMethod::Head => "HEAD",
    }
}

/// 收集 `ureq::Response` 中的全部响应头。
pub(crate) fn collect_headers(resp: &ureq::Response) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for name in resp.headers_names() {
        if let Some(val) = resp.header(&name) {
            map.insert(name, val.to_string());
        }
    }
    map
}

/// 按大小写无关方式检索响应头。
pub(crate) fn find_header<'a>(headers: &'a HashMap<String, String>, name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// 计算重定向目标，在跨源跳转时剥离 `Authorization` / `Cookie` / `x-api-key`。
pub(crate) fn advance_redirect(
    current: &mut HttpRequest,
    parsed: &ParsedUrl,
    loc: &str,
    status: u16,
) -> Result<(), NetError> {
    let next_url = resolve_redirect(parsed, loc)?;
    if let Ok(next_parsed) = parse_url(&next_url)
        && (next_parsed.scheme != parsed.scheme
            || next_parsed.host != parsed.host
            || next_parsed.port != parsed.port)
    {
        current.headers.retain(|k, _| {
            !k.eq_ignore_ascii_case("authorization")
                && !k.eq_ignore_ascii_case("cookie")
                && !k.eq_ignore_ascii_case("x-api-key")
        });
    }
    if matches!(status, 301..=303) && current.method == HttpMethod::Post {
        current.method = HttpMethod::Get;
        current.body = None;
    }
    current.url = next_url;
    Ok(())
}

/// 按字节上限与取消/超时守卫分片读取完整响应体。
pub(crate) fn read_bounded_bytes(
    mut reader: Box<dyn Read + Send + Sync>,
    max_bytes: usize,
    cancel: &CancelToken,
    clock: &dyn Clock,
    guard: &TimeoutGuard,
) -> Result<Vec<u8>, NetError> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        cancel.check()?;
        guard.check(clock)?;
        match reader.read(&mut buf) {
            Ok(0) => return Ok(out),
            Ok(n) => {
                if out.len().saturating_add(n) > max_bytes {
                    return Err(NetError::BodyTooLarge { max_bytes, actual_bytes: out.len().saturating_add(n) });
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(e) => return Err(NetError::Transport(e.to_string())),
        }
    }
}

/// 逐行实时消费 SSE 流，遇分片超时时立即检查 `CancelToken` 与总超时。
pub(crate) fn read_sse_lines(
    reader: Box<dyn Read + Send + Sync>,
    cancel: &CancelToken,
    clock: &dyn Clock,
    guard: &TimeoutGuard,
    on_line: &mut dyn FnMut(&str) -> Result<(), NetError>,
) -> Result<(), NetError> {
    let mut br = BufReader::new(reader);
    let mut buf = Vec::with_capacity(512);
    loop {
        cancel.check()?;
        guard.check(clock)?;
        match br.read_until(b'\n', &mut buf) {
            Ok(0) => return flush_sse_line(&mut buf, on_line),
            Ok(_) => flush_sse_line(&mut buf, on_line)?,
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(e) => {
                cancel.check()?;
                return Err(NetError::Transport(e.to_string()));
            }
        }
    }
}

/// 将单行缓冲转为 UTF-8 并剥离换行符后派发回调。
fn flush_sse_line(buf: &mut Vec<u8>, on_line: &mut dyn FnMut(&str) -> Result<(), NetError>) -> Result<(), NetError> {
    if buf.is_empty() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(buf);
    on_line(text.trim_end_matches(['\r', '\n']))?;
    buf.clear();
    Ok(())
}
