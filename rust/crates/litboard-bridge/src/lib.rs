//! LitBoard 浏览器扩展本机 HTTP 桥接服务：仅监听 `127.0.0.1`，提供常量时间鉴权与来源校验。

#![forbid(unsafe_code)]

pub mod backend;
pub mod http;
pub mod models;
pub mod security;
pub mod server;

pub use backend::{
    BridgeAttachResponse, BridgeBackend, BridgeCheckRequest, BridgeCheckResponse, BridgeFolderItem,
    BridgeSaveRequest, BridgeSaveResponse, MemoryBridgeBackend, clean_doi, decode_base64_pdf,
    is_valid_pdf_bytes, normalize_title,
};
pub use security::{
    SecurityRejection, constant_time_eq, validate_host_header, validate_origin_header, verify_token,
};
pub use server::{BridgeConfig, BridgeServer, DEFAULT_BRIDGE_PORT};
