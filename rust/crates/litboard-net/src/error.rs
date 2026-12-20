//! 网络错误类型定义，包含可重试判断、连接测试归类以及向协议错误的转换。

use litboard_protocol::{ProtocolError, ProtocolErrorCode};
use std::fmt;

/// 设置页连接测试使用的固定错误归类码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestErrorCode {
    /// 鉴权失败（401/403）。
    Unauthorized,
    /// 上游限流（429）。
    RateLimited,
    /// 目标端点不存在（404）。
    NotFound,
    /// 缺少必需密钥。
    MissingKey,
    /// 传输层网络异常或超时。
    Network,
    /// 其他未细分的错误。
    Error,
}

/// 安全网络层统一错误枚举。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// URL 语法非法或缺失主机名。
    InvalidUrl(String),
    /// 协议不在允许范围内（屏蔽 file/ftp/gopher 等危险协议）。
    BlockedScheme(String),
    /// URL 内携带凭据被禁止。
    CredentialsForbidden,
    /// 主机被策略禁止（如禁止访问本机或内网域名）。
    BlockedHost(String),
    /// 解析或字面 IP 命中私网/回环/保留段。
    BlockedIp(String),
    /// 主机不在当前白名单策略内。
    HostNotAllowed(String),
    /// 请求已被取消令牌中止。
    Cancelled,
    /// 请求在规定时限内超时。
    Timeout(u64),
    /// 上游触发长周期配额冷却。
    QuotaBlocked {
        /// 被冷却的主机名。
        host: String,
        /// 建议等待的秒数。
        retry_after_secs: u64,
    },
    /// HTTP 非 2xx 状态错误。
    HttpStatus {
        /// HTTP 状态码。
        status: u16,
        /// 上游返回的 Retry-After 秒数（若有）。
        retry_after_secs: Option<u64>,
        /// 截断后的错误响应摘要。
        body_snippet: String,
    },
    /// 重定向次数超过上限。
    TooManyRedirects(usize),
    /// 响应正文超过字节上限。
    BodyTooLarge {
        /// 允许的最大字节数。
        max_bytes: usize,
        /// 实际字节数。
        actual_bytes: usize,
    },
    /// 缺少鉴权密钥。
    MissingKey,
    /// 底层传输、DNS 或连接异常。
    Transport(String),
}

impl NetError {
    /// 判断该错误是否属于可有限重试的暂态故障。
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::HttpStatus { status, .. } => matches!(status, 429 | 500 | 502 | 503 | 504),
            Self::Transport(_) => true,
            _ => false,
        }
    }

    /// 返回错误携带的 Retry-After 秒数（若存在）。
    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            Self::HttpStatus { retry_after_secs, .. } => *retry_after_secs,
            Self::QuotaBlocked { retry_after_secs, .. } => Some(*retry_after_secs),
            _ => None,
        }
    }

    /// 将网络错误归类为设置页连接测试的固定状态码。
    pub fn classify_test_error(&self) -> TestErrorCode {
        match self {
            Self::HttpStatus { status: 401 | 403, .. } => TestErrorCode::Unauthorized,
            Self::HttpStatus { status: 429, .. } | Self::QuotaBlocked { .. } => {
                TestErrorCode::RateLimited
            }
            Self::HttpStatus { status: 404, .. } => TestErrorCode::NotFound,
            Self::MissingKey => TestErrorCode::MissingKey,
            Self::Transport(_) | Self::Timeout(_) => TestErrorCode::Network,
            _ => TestErrorCode::Error,
        }
    }

    /// 转换为跨层协议错误载荷。
    pub fn to_protocol_error(&self) -> ProtocolError {
        let code = match self {
            Self::Cancelled => ProtocolErrorCode::Cancelled,
            Self::InvalidUrl(_)
            | Self::BlockedScheme(_)
            | Self::CredentialsForbidden
            | Self::BlockedHost(_)
            | Self::BlockedIp(_)
            | Self::HostNotAllowed(_) => ProtocolErrorCode::InvalidPayload,
            Self::HttpStatus { status: 404, .. } => ProtocolErrorCode::NotFound,
            _ => ProtocolErrorCode::Internal,
        };
        ProtocolError::new(code, self.to_string())
    }
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(u) => write!(f, "无效的 URL：{u}"),
            Self::BlockedScheme(s) => write!(f, "禁止使用协议：{s}"),
            Self::CredentialsForbidden => write!(f, "禁止在 URL 中携带凭据"),
            Self::BlockedHost(h) => write!(f, "禁止访问主机：{h}"),
            Self::BlockedIp(ip) => write!(f, "禁止访问私网或保留 IP：{ip}"),
            Self::HostNotAllowed(h) => write!(f, "主机不在白名单内：{h}"),
            Self::Cancelled => write!(f, "请求已取消"),
            Self::Timeout(ms) => write!(f, "请求超时（{ms}ms）"),
            Self::QuotaBlocked { host, retry_after_secs } => {
                write!(f, "上游限流冷却中（{host}，约 {retry_after_secs}s 后恢复）")
            }
            Self::HttpStatus { status, body_snippet, .. } => {
                if body_snippet.is_empty() {
                    write!(f, "上游返回 HTTP {status}")
                } else {
                    write!(f, "上游返回 HTTP {status}：{body_snippet}")
                }
            }
            Self::TooManyRedirects(limit) => write!(f, "重定向次数超过上限（{limit}）"),
            Self::BodyTooLarge { max_bytes, actual_bytes } => {
                write!(f, "响应正文超过上限（{actual_bytes} > {max_bytes} 字节）")
            }
            Self::MissingKey => write!(f, "缺少必需的 API Key"),
            Self::Transport(msg) => write!(f, "网络传输失败：{msg}"),
        }
    }
}

impl std::error::Error for NetError {}
