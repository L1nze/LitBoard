//! 工具注册表与执行守卫：写入类工具严禁直接改库，一律产出明确的 `CommandEnvelope` 领域命令。

use crate::error::AgentError;
use crate::permissions::{
    ApprovalDecision, ApprovalLedger, PermissionMode, ToolSecurityPolicy, evaluate_permission,
    strip_reserved_security_keys,
};
use litboard_net::CancelToken;
use litboard_protocol::{CommandEnvelope, JsonPayload};
use litboard_types::RequestId;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static CMD_REQ_SEQ: AtomicU64 = AtomicU64::new(1);

/// 单个工具的元数据与安全策略声明。
#[derive(Debug, Clone)]
pub struct ToolSpec {
    /// 工具名称（模型调用名）。
    pub name: String,
    /// 给模型看的简短说明。
    pub description: String,
    /// 工具安全策略（写入/联网/敏感）。
    pub policy: ToolSecurityPolicy,
    /// 写入类工具对应的领域命令通道名（仅写工具填写）。
    pub domain_channel: Option<String>,
}

/// 宿主独占的工具执行上下文（模型参数不得覆盖任何字段）。
pub struct ToolExecutionContext<'a> {
    /// 宿主当前会话 ID。
    pub session_id: &'a str,
    /// 宿主当前轮次 ID。
    pub turn_id: &'a str,
    /// 当前调用 ID。
    pub call_id: &'a str,
    /// 全局权限档位。
    pub permission_mode: PermissionMode,
    /// 宿主签发的审批账本。
    pub approvals: &'a mut ApprovalLedger,
    /// 取消令牌。
    pub cancel: &'a CancelToken,
}

/// 工具执行结果：明确区分只读数据返回与写入类领域命令信封。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolOutcome {
    /// 工具直接返回的 JSON 数据，无需领域命令。
    ReadOnly(Value),
    /// 写入类工具产出的待分发领域命令（严禁直接写库）。
    DomainCommand {
        /// 标准化协议命令信封。
        command: CommandEnvelope,
        /// 面向会话与用户的简短摘要。
        summary: String,
    },
}

type ReadToolHandler = Arc<dyn Fn(&Value, &str) -> Result<Value, AgentError> + Send + Sync>;
type ContextHandler =
    Arc<dyn Fn(&Value, &mut ToolExecutionContext<'_>) -> Result<Value, AgentError> + Send + Sync>;

struct RegisteredTool {
    spec: ToolSpec,
    read_handler: Option<ReadToolHandler>,
    context_handler: Option<ContextHandler>,
}

/// AI 助手工具注册与受控执行中心。
#[derive(Default)]
pub struct ToolRegistry {
    tools: HashMap<String, RegisteredTool>,
}

impl ToolRegistry {
    /// 创建包含默认只读与标准写入命令工具的注册表。
    pub fn with_defaults() -> Self {
        let mut reg = Self::default();
        reg.register_write_command(
            "add_to_library",
            "将文献加入正式文献库（经由领域命令去重提交）",
            "library:add-papers",
            true,
        );
        reg.register_write_command(
            "update_paper",
            "更新正式文献库条目字段（经由领域命令提交）",
            "library:update-paper",
            true,
        );
        reg.register_write_command(
            "create_note",
            "新建或保存文献笔记（经由领域命令提交）",
            "library:save-note",
            true,
        );
        reg.register_write_command(
            "edit_file",
            "写入或修改本地文档（经由领域命令提交）",
            "agent:write-output",
            false,
        );
        reg
    }

    /// 注册一个只读工具及其处理闭包。
    pub fn register_read_tool<F>(
        &mut self,
        name: impl Into<String>,
        description: impl Into<String>,
        is_network: bool,
        is_sensitive: bool,
        handler: F,
    ) where
        F: Fn(&Value, &str) -> Result<Value, AgentError> + Send + Sync + 'static,
    {
        let name = name.into();
        self.tools.insert(
            name.clone(),
            RegisteredTool {
                spec: ToolSpec {
                    name,
                    description: description.into(),
                    policy: ToolSecurityPolicy { is_write: false, is_network, is_sensitive },
                    domain_channel: None,
                },
                read_handler: Some(Arc::new(handler)),
                context_handler: None,
            },
        );
    }

    /// 注册通过领域命令执行的写入工具。
    pub fn register_write_command(
        &mut self,
        name: impl Into<String>,
        description: impl Into<String>,
        domain_channel: impl Into<String>,
        is_sensitive: bool,
    ) {
        let name = name.into();
        self.tools.insert(
            name.clone(),
            RegisteredTool {
                spec: ToolSpec {
                    name,
                    description: description.into(),
                    policy: ToolSecurityPolicy { is_write: true, is_network: false, is_sensitive },
                    domain_channel: Some(domain_channel.into()),
                },
                read_handler: None,
                context_handler: None,
            },
        );
    }

    /// 注册按实际目标检查权限的文件工具。
    pub(crate) fn register_file_tool<F>(&mut self, name: &str, handler: F)
    where
        F: Fn(&Value, &mut ToolExecutionContext<'_>) -> Result<Value, AgentError> + Send + Sync + 'static,
    {
        self.tools.insert(name.into(), RegisteredTool {
            spec: ToolSpec {
                name: name.into(),
                description: "访问本地文件".into(),
                policy: ToolSecurityPolicy {
                    is_write: name == "edit_file", is_network: false, is_sensitive: false,
                },
                domain_channel: None,
            },
            read_handler: None,
            context_handler: Some(Arc::new(handler)),
        });
    }

    /// 清洗参数并执行工具或生成命令。
    pub fn execute(
        &self,
        tool_name: &str,
        raw_args: &Value,
        ctx: &mut ToolExecutionContext<'_>,
    ) -> Result<ToolOutcome, AgentError> {
        ctx.cancel.check()?;
        let entry = self
            .tools
            .get(tool_name)
            .ok_or_else(|| AgentError::NotFound(format!("未注册的工具：{tool_name}")))?;
        let clean_args = strip_reserved_security_keys(raw_args, ctx.session_id, ctx.turn_id)?;
        if let Some(handler) = &entry.context_handler {
            return Ok(ToolOutcome::ReadOnly(handler(&clean_args, ctx)?));
        }
        enforce_approval(&entry.spec, ctx)?;
        ctx.cancel.check()?;
        if entry.spec.policy.is_write {
            return build_write_command(&entry.spec, &clean_args, ctx);
        }
        let handler = entry
            .read_handler
            .as_ref()
            .ok_or_else(|| AgentError::InvalidInput(format!("只读工具缺少处理器：{tool_name}")))?;
        Ok(ToolOutcome::ReadOnly(handler(&clean_args, ctx.session_id)?))
    }

    /// 查询已注册的工具规范。
    pub fn spec_of(&self, tool_name: &str) -> Option<&ToolSpec> {
        self.tools.get(tool_name).map(|e| &e.spec)
    }
}

/// 强制校验权限与宿主审批账本（消费一次性授权，防重放）。
fn enforce_approval(spec: &ToolSpec, ctx: &mut ToolExecutionContext<'_>) -> Result<(), AgentError> {
    match evaluate_permission(ctx.permission_mode, spec.policy) {
        ApprovalDecision::Allowed => Ok(()),
        ApprovalDecision::RequiresApproval(reason) => {
            if ctx.approvals.consume(ctx.session_id, ctx.turn_id, ctx.call_id, &spec.name) {
                Ok(())
            } else {
                Err(AgentError::ApprovalRequired { tool: spec.name.clone(), reason })
            }
        }
    }
}

/// 为写入类工具构造携带宿主身份的 `CommandEnvelope` 领域命令。
fn build_write_command(
    spec: &ToolSpec,
    clean_args: &Value,
    ctx: &ToolExecutionContext<'_>,
) -> Result<ToolOutcome, AgentError> {
    let channel = spec
        .domain_channel
        .as_deref()
        .ok_or_else(|| AgentError::InvalidInput(format!("写入工具缺少领域通道：{}", spec.name)))?;
    let seq = CMD_REQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let req_id = RequestId::new(format!("agent_cmd_{seq}"))
        .map_err(|e| AgentError::InvalidInput(e.to_string()))?;
    let payload_obj = json!({
        "sessionId": ctx.session_id,
        "turnId": ctx.turn_id,
        "callId": ctx.call_id,
        "tool": spec.name,
        "args": clean_args
    });
    let envelope = CommandEnvelope::new(req_id, channel, JsonPayload::new(payload_obj.to_string()));
    Ok(ToolOutcome::DomainCommand {
        command: envelope,
        summary: format!("已生成领域命令 {channel}（等待组合根提交）"),
    })
}
