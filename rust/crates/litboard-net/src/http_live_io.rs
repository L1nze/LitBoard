//! `LiveHttpClient` 底层辅助：重定向跨源头剥离、可取消请求派发与非阻塞分片/逐行读取。

use crate::cancel::{CancelToken, Clock, TimeoutGuard};
use crate::error::NetError;
use crate::types::{HttpMethod, HttpRequest};
use crate::url::{ParsedUrl, parse_url, resolve_redirect};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

/// 取消与超时轮询步长（毫秒），不用于底层 socket 读超时。
const CANCEL_POLL_SLICE_MS: u64 = 150;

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

/// 万方密钥不允许重定向；其他凭据在跨源跳转时剥离。
pub(crate) fn advance_redirect(
    current: &mut HttpRequest,
    parsed: &ParsedUrl,
    loc: &str,
    status: u16,
) -> Result<(), NetError> {
    if current.headers.keys().any(|key| key.eq_ignore_ascii_case("x-app-key")) {
        return Err(NetError::HttpStatus { status, retry_after_secs: None, body_snippet: "已拒绝带应用密钥的重定向".into() });
    }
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
                && !k.eq_ignore_ascii_case("x-els-apikey")
                && !k.eq_ignore_ascii_case("x-app-key")
        });
    }
    if matches!(status, 301..=303) && current.method == HttpMethod::Post {
        current.method = HttpMethod::Get;
        current.body = None;
    }
    current.url = next_url;
    Ok(())
}

/// 在独立线程执行单跳 `ureq` 请求，同时以 150ms 步长响应 `CancelToken` 与总超时。
pub(crate) fn dispatch_request_cancellable(
    agent: ureq::Agent,
    req: &HttpRequest,
    cancel: &CancelToken,
    clock: &dyn Clock,
    guard: &TimeoutGuard,
) -> Result<ureq::Response, NetError> {
    let (tx, rx) = mpsc::channel();
    let req_owned = req.clone();
    thread::spawn(move || {
        let mut builder = agent.request(method_str(req_owned.method), &req_owned.url);
        for (k, v) in &req_owned.headers {
            builder = builder.set(k, v);
        }
        let result = match &req_owned.body {
            Some(bytes) => builder.send_bytes(bytes),
            None => builder.call(),
        };
        let _ = tx.send(result);
    });
    wait_for_response(rx, cancel, clock, guard)
}

/// 轮询等待单跳 HTTP 响应，遇取消或总超时立即返回。
fn wait_for_response(
    rx: mpsc::Receiver<Result<ureq::Response, ureq::Error>>,
    cancel: &CancelToken,
    clock: &dyn Clock,
    guard: &TimeoutGuard,
) -> Result<ureq::Response, NetError> {
    let slice = Duration::from_millis(CANCEL_POLL_SLICE_MS);
    loop {
        cancel.check()?;
        guard.check(clock)?;
        match rx.recv_timeout(slice) {
            Ok(Ok(resp)) => return Ok(resp),
            Ok(Err(ureq::Error::Status(_, resp))) => return Ok(resp),
            Ok(Err(ureq::Error::Transport(t))) => {
                cancel.check()?;
                return Err(NetError::Transport(t.to_string()));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(NetError::Transport("HTTP 请求工作线程意外退出".into()));
            }
        }
    }
}

/// 按字节上限与取消/超时守卫分片读取完整响应体。
pub(crate) fn read_bounded_bytes(
    mut reader: Box<dyn Read + Send + Sync>,
    max_bytes: usize,
    cancel: &CancelToken,
    clock: &dyn Clock,
    guard: &TimeoutGuard,
) -> Result<Vec<u8>, NetError> {
    let (tx, rx) = mpsc::sync_channel::<Result<Vec<u8>, String>>(16);
    thread::spawn(move || pump_chunks(&mut *reader, tx));
    let mut out = Vec::new();
    let slice = Duration::from_millis(CANCEL_POLL_SLICE_MS);
    loop {
        cancel.check()?;
        guard.check(clock)?;
        match rx.recv_timeout(slice) {
            Ok(Ok(chunk)) if chunk.is_empty() => return Ok(out),
            Ok(Ok(chunk)) => append_bounded(&mut out, &chunk, max_bytes)?,
            Ok(Err(err)) => return Err(NetError::Transport(err)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(out),
        }
    }
}

/// 后台循环从响应体读取字节分片并推送到有界通道。
fn pump_chunks(reader: &mut dyn Read, tx: mpsc::SyncSender<Result<Vec<u8>, String>>) {
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => { let _ = tx.send(Ok(Vec::new())); return; }
            Ok(n) => if tx.send(Ok(buf[..n].to_vec())).is_err() { return; },
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            Err(e) => { let _ = tx.send(Err(e.to_string())); return; }
        }
    }
}

/// 校验累计字节上限并追加分片数据。
fn append_bounded(out: &mut Vec<u8>, chunk: &[u8], max_bytes: usize) -> Result<(), NetError> {
    let next_len = out.len().saturating_add(chunk.len());
    if next_len > max_bytes {
        return Err(NetError::BodyTooLarge { max_bytes, actual_bytes: next_len });
    }
    out.extend_from_slice(chunk);
    Ok(())
}

/// 逐行实时消费 SSE 流，在任意慢首包或断流停顿期间及时响应 `CancelToken` 与总超时。
pub(crate) fn read_sse_lines(
    reader: Box<dyn Read + Send + Sync>,
    cancel: &CancelToken,
    clock: &dyn Clock,
    guard: &TimeoutGuard,
    on_line: &mut dyn FnMut(&str) -> Result<(), NetError>,
) -> Result<(), NetError> {
    let (tx, rx) = mpsc::sync_channel::<Result<Option<String>, String>>(32);
    thread::spawn(move || pump_sse_lines(reader, tx));
    let slice = Duration::from_millis(CANCEL_POLL_SLICE_MS);
    loop {
        cancel.check()?;
        guard.check(clock)?;
        match rx.recv_timeout(slice) {
            Ok(Ok(Some(line))) => on_line(&line)?,
            Ok(Ok(None)) => return Ok(()),
            Ok(Err(err)) => {
                cancel.check()?;
                return Err(NetError::Transport(err));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

/// 后台逐行读取 SSE 响应体并剥离行尾换行符后发往通道。
fn pump_sse_lines(
    reader: Box<dyn Read + Send + Sync>,
    tx: mpsc::SyncSender<Result<Option<String>, String>>,
) {
    let mut br = BufReader::new(reader);
    let mut buf = Vec::with_capacity(512);
    loop {
        match br.read_until(b'\n', &mut buf) {
            Ok(0) => {
                if !buf.is_empty() {
                    let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
                    let _ = tx.send(Ok(Some(line)));
                }
                let _ = tx.send(Ok(None));
                return;
            }
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
                buf.clear();
                if tx.send(Ok(Some(line))).is_err() { return; }
            }
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {}
            Err(e) => { let _ = tx.send(Err(e.to_string())); return; }
        }
    }
}
