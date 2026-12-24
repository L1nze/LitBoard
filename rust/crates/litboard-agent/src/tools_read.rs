//! 工具回执与仅用于下一次模型请求的图片分离。

use super::{RegisteredTool, ToolExecutionContext, ToolOutcome, ToolRegistry, ToolSecurityPolicy, ToolSpec, build_write_command, enforce_approval, strip_reserved_security_keys};
use crate::error::AgentError;
use crate::messages::{ChatMessage, MessageMedia};
use serde_json::{Value, json};
use std::sync::Arc;
#[path = "web_page_tools.rs"]
mod web_page;

pub(super) type PagedReadHandler = Arc<dyn Fn(&Value, &mut ToolExecutionContext<'_>, &ReadView<'_>) -> Result<ReadResult, AgentError> + Send + Sync>;

pub(crate) const MAX_TOOL_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_TOOL_IMAGES: usize = 8;
pub(crate) const VISION_UNAVAILABLE: &str = "当前模型不支持或未确认支持图片理解。请切换视觉模型，或使用正文读取、OCR。";

pub(crate) struct ReadView<'a> {
    pub transcript: &'a [ChatMessage],
    pub text_cap: usize,
    pub image_bytes: usize,
    pub image_slots: usize,
    pub vision: bool,
}

impl ReadView<'_> {
    /// 检查模型能力和当前批次剩余图像预算。
    pub(crate) fn require_vision(&self) -> Result<(), AgentError> {
        if !self.vision { return Err(AgentError::InvalidInput(VISION_UNAVAILABLE.into())); }
        if self.image_bytes == 0 || self.image_slots == 0 {
            return Err(AgentError::BudgetExceeded("本批图片达到数量或大小上限，请在下一批续读".into()));
        }
        Ok(())
    }
}

pub(crate) struct ReadResult {
    pub data: Value,
    pub media: Vec<MessageMedia>,
}

impl From<Value> for ReadResult {
    /// 为普通分页结果构造纯文字回执。
    fn from(data: Value) -> Self { Self { data, media: Vec::new() } }
}

pub(crate) struct ToolExecution {
    pub outcome: ToolOutcome,
    pub media: Vec<MessageMedia>,
    pub structured: bool,
}

impl ToolRegistry {
    /// 注册读取宿主视图的结构化工具。
    pub(crate) fn register_paged_read<F>(&mut self, name: &str, description: &str, sensitive: bool, handler: F)
    where F: Fn(&Value, &mut ToolExecutionContext<'_>, &ReadView<'_>) -> Result<ReadResult, AgentError> + Send + Sync + 'static {
        self.tools.insert(name.into(), RegisteredTool {
            spec: ToolSpec { name: name.into(), description: description.into(), domain_channel: None,
                policy: ToolSecurityPolicy { is_write: false, is_network: false, is_sensitive: sensitive } },
            read_handler: None, context_handler: None, paged_read_handler: Some(Arc::new(handler)),
        });
    }

    /// 清洗参数并执行工具，图片仅交给模型运行时。
    pub(crate) fn execute_for_model(&self, name: &str, raw_args: &Value, ctx: &mut ToolExecutionContext<'_>, view: &ReadView<'_>) -> Result<ToolExecution, AgentError> {
        ctx.cancel.check()?;
        let entry = self.tools.get(name).ok_or_else(|| AgentError::NotFound(format!("未注册的工具：{name}")))?;
        let args = strip_reserved_security_keys(raw_args, ctx.session_id, ctx.turn_id)?;
        if entry.spec.domain_channel.as_deref() == Some(web_page::CHANNEL) {
            let outcome = web_page::execute(entry, raw_args, args, ctx, view.text_cap)?;
            return Ok(ToolExecution { outcome, media: Vec::new(), structured: true });
        }
        if let Some(handler) = &entry.paged_read_handler {
            let result = handler(&args, ctx, view)?;
            ctx.cancel.check()?;
            let (data, media) = if fits_json(&result.data, view.text_cap) { (result.data, result.media) }
                else { (json!({"ok":false,"error":"工具结果超过文字预算，请缩小读取范围"}), Vec::new()) };
            return Ok(ToolExecution { outcome: ToolOutcome::ReadOnly(data), media, structured: true });
        }
        Ok(ToolExecution { outcome: ordinary_outcome(entry, &args, ctx)?, media: Vec::new(), structured: false })
    }
}

/// 执行现有读取与领域工具。
fn ordinary_outcome(entry: &RegisteredTool, args: &Value, ctx: &mut ToolExecutionContext<'_>) -> Result<ToolOutcome, AgentError> {
    if let Some(handler) = &entry.context_handler {
        return Ok(ToolOutcome::ReadOnly(handler(args, ctx)?));
    }
    enforce_approval(&entry.spec, ctx)?;
    ctx.cancel.check()?;
    if entry.spec.policy.is_write { return build_write_command(&entry.spec, args, ctx); }
    let handler = entry.read_handler.as_ref()
        .ok_or_else(|| AgentError::InvalidInput(format!("只读工具缺少处理器：{}", entry.spec.name)))?;
    Ok(ToolOutcome::ReadOnly(handler(args, ctx.session_id)?))
}

/// 视觉外发需要既有档位或本次调用授权。
pub(crate) fn approve_image(name: &str, ctx: &mut ToolExecutionContext<'_>) -> Result<(), AgentError> {
    let spec = ToolSpec { name: name.into(), description: String::new(), domain_channel: None,
        policy: ToolSecurityPolicy { is_write: false, is_network: false, is_sensitive: true } };
    match enforce_approval(&spec, ctx) {
        Err(AgentError::ApprovalRequired { tool, .. }) => Err(AgentError::ApprovalRequired {
            tool, reason: "将指定附件的图像交给当前模型".into(),
        }),
        result => result,
    }
}

/// 按转义后的字符数核对工具回执预算。
pub(crate) fn fits_json(data: &Value, cap: usize) -> bool {
    data.to_string().chars().count() <= cap.min(10_000)
}
