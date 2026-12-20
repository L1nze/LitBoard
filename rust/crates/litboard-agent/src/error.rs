//! AI 助手核心统一错误定义，区分可重试网络错误、不可重试上游错误与权限/持久化错误。

use litboard_net::NetError;
use litboard_protocol::{ProtocolError, ProtocolErrorCode};
use std::fmt;

/// AI 助手协议、流式执行、会话持久化、权限审批与工具调度的统一错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentError {
    /// 参数或会话文档非法。
    InvalidInput(String),
    /// 上游流式或接口返回的业务错误（严禁自动重试）。
    UpstreamError(String),
    /// 底层网络、安全策略或 HTTP 错误。
    Network(NetError),
    /// 执行已被取消。
    Cancelled,
    /// 缺少所需审批授权（模型参数不得伪造）。
    ApprovalRequired {
        /// 需审批的工具名。
        tool: String,
        /// 审批原因说明。
        reason: String,
    },
    /// 检测到跨会话或跨轮次冒充请求。
    CrossSessionForbidden(String),
    /// 会话或目标实体不存在。
    NotFound(String),
    /// 会话正处于流式/压缩忙碌状态，拒绝分叉等冲突操作。
    SessionBusy(String),
    /// 磁盘写入、原子重命名或校验失败（触发 fail-closed 停轮）。
    PersistenceFailed(String),
    /// 超出请求步数或卡死护栏。
    BudgetExceeded(String),
}

impl AgentError {
    /// 转换为跨层协议错误。
    pub fn to_protocol_error(&self) -> ProtocolError {
        let code = match self {
            Self::Cancelled => ProtocolErrorCode::Cancelled,
            Self::InvalidInput(_) | Self::ApprovalRequired { .. } | Self::CrossSessionForbidden(_) => {
                ProtocolErrorCode::InvalidPayload
            }
            Self::NotFound(_) => ProtocolErrorCode::NotFound,
            Self::SessionBusy(_) => ProtocolErrorCode::Conflict,
            Self::Network(e) => return e.to_protocol_error(),
            Self::UpstreamError(_) | Self::PersistenceFailed(_) | Self::BudgetExceeded(_) => {
                ProtocolErrorCode::Internal
            }
        };
        ProtocolError::new(code, self.to_string())
    }
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(m) => write!(f, "参数错误：{m}"),
            Self::UpstreamError(m) => write!(f, "上游模型返回错误：{m}"),
            Self::Network(e) => write!(f, "{e}"),
            Self::Cancelled => write!(f, "该轮执行已取消"),
            Self::ApprovalRequired { tool, reason } => write!(f, "工具 {tool} 需要用户审批：{reason}"),
            Self::CrossSessionForbidden(m) => write!(f, "拒绝跨会话或跨轮次越权操作：{m}"),
            Self::NotFound(m) => write!(f, "目标不存在：{m}"),
            Self::SessionBusy(m) => write!(f, "会话正忙：{m}"),
            Self::PersistenceFailed(m) => write!(f, "会话持久化失败：{m}"),
            Self::BudgetExceeded(m) => write!(f, "超出助手执行预算：{m}"),
        }
    }
}

impl std::error::Error for AgentError {}

impl From<NetError> for AgentError {
    fn from(value: NetError) -> Self {
        match value {
            NetError::Cancelled => Self::Cancelled,
            other => Self::Network(other),
        }
    }
}

impl From<std::io::Error> for AgentError {
    fn from(value: std::io::Error) -> Self {
        Self::PersistenceFailed(value.to_string())
    }
}

impl From<serde_json::Error> for AgentError {
    fn from(value: serde_json::Error) -> Self {
        Self::InvalidInput(value.to_string())
    }
}
