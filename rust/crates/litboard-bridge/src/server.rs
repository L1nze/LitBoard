//! 本机回环 HTTP 桥接服务器：严格仅绑定 `127.0.0.1`，处理健康检查、查重、收藏与 PDF 挂载。

use crate::backend::{
    BridgeBackend, BridgeCheckRequest, BridgeSaveRequest, decode_base64_pdf,
};
use crate::http::{HttpParseError, ParsedHttpRequest, read_http_request, write_json_response};
use crate::security::{validate_host_header, validate_origin_header, verify_token};
use serde_json::{Value, json};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// 默认本机桥接监听端口（对齐 `electron/bridge-server.js`）。
pub const DEFAULT_BRIDGE_PORT: u16 = 24117;
const DEFAULT_MAX_JSON_BYTES: usize = 1024 * 1024;
const DEFAULT_MAX_PDF_BYTES: usize = 64 * 1024 * 1024;

/// 桥接服务器启动配置。
#[derive(Clone)]
pub struct BridgeConfig {
    /// 监听端口（设为 `0` 时由操作系统分配本机回环临时端口）。
    pub port: u16,
    /// 固定访问令牌（用于 Bearer / `X-LitBoard-Token` 常量时间鉴权）。
    pub token: String,
    /// JSON 请求体大小上限（默认 1 MiB）。
    pub max_json_bytes: usize,
    /// PDF 上传大小上限（默认 64 MiB）。
    pub max_pdf_bytes: usize,
}

impl std::fmt::Debug for BridgeConfig {
    /// 调试输出省略配对令牌。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BridgeConfig")
            .field("port", &self.port)
            .field("max_json_bytes", &self.max_json_bytes)
            .field("max_pdf_bytes", &self.max_pdf_bytes)
            .finish_non_exhaustive()
    }
}

impl BridgeConfig {
    /// 构造默认配置（绑定指定端口与固定令牌）。
    pub fn new(port: u16, token: impl Into<String>) -> Self {
        Self {
            port,
            token: token.into(),
            max_json_bytes: DEFAULT_MAX_JSON_BYTES,
            max_pdf_bytes: DEFAULT_MAX_PDF_BYTES,
        }
    }
}

/// 运行中的本机回环 HTTP 桥接服务器句柄。
pub struct BridgeServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl BridgeServer {
    /// 严格仅绑定 `127.0.0.1:<port>` 并启动后台请求接收循环。
    pub fn start(config: BridgeConfig, backend: Arc<dyn BridgeBackend>) -> io::Result<Self> {
        let bind_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, config.port));
        let listener = TcpListener::bind(bind_addr)?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&shutdown);
        let cfg = Arc::new(config);
        let worker = thread::spawn(move || {
            accept_loop(listener, addr.port(), cfg, backend, stop_flag);
        });
        Ok(Self { addr, shutdown, worker: Some(worker) })
    }

    /// 返回实际绑定的 `127.0.0.1` 套接字地址。
    pub const fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// 优雅停止监听线程（非阻塞监听轮询，无需阻塞回环自连）。
    pub fn stop(mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for BridgeServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

/// 后台非阻塞接收循环，便于及时响应停止信号。
fn accept_loop(
    listener: TcpListener,
    bound_port: u16,
    config: Arc<BridgeConfig>,
    backend: Arc<dyn BridgeBackend>,
    shutdown: Arc<AtomicBool>,
) {
    while !shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                handle_connection(&mut stream, bound_port, &config, backend.as_ref());
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(_) => break,
        }
    }
}

/// 处理单个 HTTP 连接：解析、来源/Host 校验、令牌鉴权与路由分发。
fn handle_connection(
    stream: &mut TcpStream,
    bound_port: u16,
    config: &BridgeConfig,
    backend: &dyn BridgeBackend,
) {
    let req = match read_http_request(stream, config.max_pdf_bytes) {
        Ok(r) => r,
        Err(HttpParseError::Closed) => return,
        Err(HttpParseError::PayloadTooLarge) => {
            let _ = send_json(stream, 413, &json!({"ok": false, "error": "请求体过大"}), None);
            return;
        }
        Err(HttpParseError::BadRequest(msg)) => {
            let _ = send_json(stream, 400, &json!({"ok": false, "error": msg}), None);
            return;
        }
    };
    if let Err(rej) = validate_host_header(req.headers.get("host").map(String::as_str), bound_port) {
        let _ = send_json(stream, rej.status, &json!({"ok": false, "error": rej.message}), None);
        return;
    }
    let cors = match validate_origin_header(req.headers.get("origin").map(String::as_str)) {
        Ok(origin) => origin,
        Err(rej) => {
            let _ = send_json(stream, rej.status, &json!({"ok": false, "error": rej.message}), None);
            return;
        }
    };
    let (status, payload) = route_request(&req, config, backend);
    let _ = send_json(stream, status, &payload, cors.as_deref());
}

/// 执行路由分发与鉴权校验。
fn route_request(
    req: &ParsedHttpRequest,
    config: &BridgeConfig,
    backend: &dyn BridgeBackend,
) -> (u16, Value) {
    if req.method == "OPTIONS" {
        return (204, json!({}));
    }
    if req.method == "GET" && (req.path == "/ping" || req.path == "/health") {
        return (200, json!({ "ok": true, "app": "LitBoard" }));
    }
    if let Err(rej) = verify_token(&req.headers, &config.token) {
        return (rej.status, json!({ "ok": false, "error": rej.message }));
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/folders") => {
            let (folders, current_id) = backend.list_folders();
            (200, json!({ "ok": true, "folders": folders, "currentFolderId": current_id }))
        }
        ("GET", "/check") => handle_check_query(req, backend),
        ("POST", "/check") => handle_check_post(req, config.max_json_bytes, backend),
        ("POST", "/save") => handle_save(req, config.max_json_bytes, backend),
        ("POST", "/attach-pdf") => handle_attach_pdf(req, backend),
        _ => (404, json!({ "ok": false, "error": "未知接口" })),
    }
}

fn handle_check_query(req: &ParsedHttpRequest, backend: &dyn BridgeBackend) -> (u16, Value) {
    let check_req = BridgeCheckRequest {
        doi: req.query.get("doi").cloned().unwrap_or_default(),
        title: req.query.get("title").cloned().unwrap_or_default(),
    };
    (200, serde_json::to_value(backend.check_duplicate(&check_req)).unwrap_or_default())
}

fn handle_check_post(
    req: &ParsedHttpRequest,
    max_json: usize,
    backend: &dyn BridgeBackend,
) -> (u16, Value) {
    if req.body.len() > max_json {
        return (413, json!({ "ok": false, "error": "请求体过大" }));
    }
    let Ok(check_req) = serde_json::from_slice::<BridgeCheckRequest>(&req.body) else {
        return (400, json!({ "ok": false, "error": "无效 JSON" }));
    };
    (200, serde_json::to_value(backend.check_duplicate(&check_req)).unwrap_or_default())
}

fn handle_save(
    req: &ParsedHttpRequest,
    max_json: usize,
    backend: &dyn BridgeBackend,
) -> (u16, Value) {
    if req.body.len() > max_json {
        return (413, json!({ "ok": false, "error": "请求体过大" }));
    }
    let Ok(save_req) = serde_json::from_slice::<BridgeSaveRequest>(&req.body) else {
        return (400, json!({ "ok": false, "error": "无效 JSON" }));
    };
    match backend.save_paper(&save_req) {
        Ok(resp) => (200, serde_json::to_value(resp).unwrap_or_default()),
        Err(msg) => (422, json!({ "ok": false, "error": msg })),
    }
}

fn handle_attach_pdf(req: &ParsedHttpRequest, backend: &dyn BridgeBackend) -> (u16, Value) {
    let content_type = req.headers.get("content-type").map(String::as_str).unwrap_or("");
    if content_type.to_ascii_lowercase().starts_with("application/pdf") {
        let paper_id = req.query.get("paperId").map(String::as_str).unwrap_or("");
        if paper_id.is_empty() {
            return (422, json!({ "ok": false, "error": "缺少 paperId" }));
        }
        let file_name = req.query.get("fileName").map(String::as_str).unwrap_or("");
        let resp = backend.attach_pdf(paper_id, file_name, &req.body);
        return (200, serde_json::to_value(resp).unwrap_or_default());
    }
    let Ok(val) = serde_json::from_slice::<Value>(&req.body) else {
        return (400, json!({ "ok": false, "error": "无效 JSON" }));
    };
    let paper_id = val.get("paperId").and_then(Value::as_str).unwrap_or("");
    if paper_id.is_empty() {
        return (422, json!({ "ok": false, "error": "缺少 paperId" }));
    }
    let b64 = val.get("pdfBase64").and_then(Value::as_str).unwrap_or("");
    let file_name = val.get("fileName").and_then(Value::as_str).unwrap_or("");
    let bytes = match decode_base64_pdf(b64) {
        Ok(b) => b,
        Err(_) => return (200, json!({ "ok": false, "attached": false, "error": "PDF 字节无效" })),
    };
    let resp = backend.attach_pdf(paper_id, file_name, &bytes);
    (200, serde_json::to_value(resp).unwrap_or_default())
}

fn send_json(
    stream: &mut TcpStream,
    status: u16,
    payload: &Value,
    cors_origin: Option<&str>,
) -> io::Result<()> {
    let body = if status == 204 {
        Vec::new()
    } else {
        serde_json::to_vec(payload).unwrap_or_default()
    };
    write_json_response(stream, status, &body, cors_origin)
}
