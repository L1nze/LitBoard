//! 权限审批与防伪造护栏：三档审批策略、宿主签发授权账本与模型参数安全清洗。

use crate::error::AgentError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// 模型参数中禁止用于权限、令牌或跨会话身份判定的保留键。
const RESERVED_SECURITY_KEYS: &[&str] = &[
    "approved",
    "__approved",
    "approvalToken",
    "approval_token",
    "permissionMode",
    "permission_mode",
    "bypassApproval",
    "bypass_approval",
    "sessionId",
    "session_id",
    "turnId",
    "turn_id",
    "hostGrant",
    "host_grant",
];

/// 全局三档权限模式（对齐 `js/agentpermissions.js`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionMode {
    /// 请求批准：写入、正式库变更、联网与敏感操作均需用户确认。
    Ask,
    /// 自动批准（默认）：普通读取/检索自动执行，写入正式库、覆盖与敏感操作需确认。
    #[default]
    Auto,
    /// 完全访问：已启用的工具直接执行。
    Full,
}

impl PermissionMode {
    /// 解析持久化的权限档位；空值回退 `Auto`，非法值回退最保守的 `Ask`。
    pub fn parse_normalized(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            None | Some("") | Some("auto") => Self::Auto,
            Some("full") => Self::Full,
            Some("ask") | Some(_) => Self::Ask,
        }
    }
}

/// 工具权限属性声明。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolSecurityPolicy {
    /// 是否属于写入/修改类工具（必须经由领域命令执行）。
    pub is_write: bool,
    /// 是否需要发起外部网络请求。
    pub is_network: bool,
    /// 是否涉及敏感位置、覆盖已有文件或变更正式文献库。
    pub is_sensitive: bool,
}

/// 权限评估结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalDecision {
    /// 策略直接放行或已持有合法宿主审批。
    Allowed,
    /// 需要用户显式批准后方可继续。
    RequiresApproval(String),
}

/// 由宿主（UI/主进程）签发的单次工具审批授权，绑定会话、轮次、调用 ID 与工具名。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ApprovalGrant {
    /// 宿主会话 ID。
    pub session_id: String,
    /// 宿主轮次 ID。
    pub turn_id: String,
    /// 待放行的工具调用 ID。
    pub call_id: String,
    /// 待放行的工具名。
    pub tool_name: String,
}

/// 宿主独占的审批账本：只有宿主代码可写入，模型工具参数无法注入或伪造。
#[derive(Debug, Default, Clone)]
pub struct ApprovalLedger {
    grants: HashSet<ApprovalGrant>,
}

impl ApprovalLedger {
    /// 登记一条由用户确认通过的工具调用授权。
    pub fn grant(&mut self, grant: ApprovalGrant) {
        self.grants.insert(grant);
    }

    /// 校验当前会话与轮次下该工具调用是否已获宿主批准。
    pub fn is_granted(&self, session_id: &str, turn_id: &str, call_id: &str, tool_name: &str) -> bool {
        self.grants.contains(&ApprovalGrant {
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            call_id: call_id.to_string(),
            tool_name: tool_name.to_string(),
        })
    }

    /// 消费并吊销一次性授权（避免同一 call_id 被重复利用）。
    pub fn consume(&mut self, session_id: &str, turn_id: &str, call_id: &str, tool_name: &str) -> bool {
        self.grants.remove(&ApprovalGrant {
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            call_id: call_id.to_string(),
            tool_name: tool_name.to_string(),
        })
    }
}

/// 评估某次工具调用是否需要审批（严格依赖宿主 `mode` 与 `policy`，完全无视模型参数）。
pub fn evaluate_permission(mode: PermissionMode, policy: ToolSecurityPolicy) -> ApprovalDecision {
    if mode == PermissionMode::Full {
        return ApprovalDecision::Allowed;
    }
    if policy.is_sensitive {
        return ApprovalDecision::RequiresApproval("涉及敏感写入或正式文献库变更".to_string());
    }
    if mode == PermissionMode::Ask && (policy.is_write || policy.is_network) {
        return ApprovalDecision::RequiresApproval("当前处于「请求批准」模式".to_string());
    }
    ApprovalDecision::Allowed
}

/// 检测模型参数是否试图冒充其他会话或轮次，并在返回前剥离全部保留安全键。
pub fn strip_reserved_security_keys(
    raw_args: &Value,
    host_session_id: &str,
    host_turn_id: &str,
) -> Result<Value, AgentError> {
    let Some(map) = raw_args.as_object() else {
        return Ok(raw_args.clone());
    };
    for key in ["sessionId", "session_id"] {
        if let Some(claimed) = map.get(key).and_then(Value::as_str)
            && !claimed.is_empty()
            && claimed != host_session_id
        {
            return Err(AgentError::CrossSessionForbidden(format!(
                "模型参数声明会话 {claimed} 与宿主会话 {host_session_id} 不一致"
            )));
        }
    }
    for key in ["turnId", "turn_id"] {
        if let Some(claimed) = map.get(key).and_then(Value::as_str)
            && !claimed.is_empty()
            && !host_turn_id.is_empty()
            && claimed != host_turn_id
        {
            return Err(AgentError::CrossSessionForbidden(format!(
                "模型参数声明轮次 {claimed} 与宿主轮次 {host_turn_id} 不一致"
            )));
        }
    }
    let mut sanitized = serde_json::Map::new();
    for (k, v) in map {
        if !RESERVED_SECURITY_KEYS.contains(&k.as_str()) {
            sanitized.insert(k.clone(), v.clone());
        }
    }
    Ok(Value::Object(sanitized))
}
