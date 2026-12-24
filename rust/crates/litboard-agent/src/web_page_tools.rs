//! 仅使用宿主身份，按实际归档目标申请权限。
use super::{RegisteredTool, ToolExecutionContext, ToolOutcome, ToolRegistry, build_write_command, enforce_approval};
use crate::{AgentError, ResearchToolDeps};
use crate::research_tools_ops::web_page::{Cache, fetch};
use serde_json::{Value, json};

pub(super) const CHANNEL: &str = "library:save-web-snapshot";

impl ToolRegistry {
    /// 抓取在后台完成，只有归档使用宿主命令。
    pub(crate) fn register_web_page(&mut self, deps: &ResearchToolDeps) {
        let cache = Cache::default();
        let http = deps.http.clone();
        let workspace = deps.workspace.clone();
        let cancel = deps.cancel.clone();
        self.register_read_tool("fetch_page", "读取学术网页，按需保存快照", true, false, move |args, session| {
            let paper = args["paperId"].as_str().and_then(|id| workspace.papers.iter()
                .find(|p| p.id.as_str() == id && p.deleted_at.is_none()));
            if !args["paperId"].is_null() && paper.is_none() {
                return Err(AgentError::NotFound("未找到该正式库文献".into()));
            }
            let mut result = fetch(http.as_ref(), &cache, args, session, &cancel)?;
            if let Some(paper) = paper {
                result["paperId"] = json!(paper.id.as_str());
                result["paperTitle"] = json!(paper.title);
                result["paperUpdatedAt"] = json!(paper.updated_at);
            }
            Ok(result)
        });
        self.mark_web_page();
    }

    /// 将网页归档绑定到专用宿主通道。
    pub(crate) fn mark_web_page(&mut self) {
        self.tools.get_mut("fetch_page").expect("fetch_page").spec.domain_channel = Some(CHANNEL.into());
    }
}

/// 核对旧会话参数，禁止伪造归档身份。
fn destination(raw: &Value, args: &Value, session: &str) -> Result<bool, AgentError> {
    let mut save = match &args["saveToSession"] {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        _ => return Err(AgentError::InvalidInput("saveToSession 需要布尔值".into())),
    };
    for key in ["sessionId", "session_id"] {
        if let Some(value) = raw.get(key).filter(|value| !value.is_null()) {
            if value.as_str() != Some(session) || session.is_empty() {
                return Err(AgentError::CrossSessionForbidden("只能保存到当前会话".into()));
            }
            save = true;
        }
    }
    if !args["paperId"].is_null() && !args["paperId"].as_str().is_some_and(|s| !s.trim().is_empty()) {
        return Err(AgentError::InvalidInput("无效 paperId".into()));
    }
    Ok(save && args["paperId"].is_null())
}

/// 先审批再联网，续读始终只返回正文。
pub(super) fn execute(entry: &RegisteredTool, raw: &Value, mut args: Value, ctx: &mut ToolExecutionContext<'_>, cap: usize) -> Result<ToolOutcome, AgentError> {
    let save = destination(raw, &args, ctx.session_id)?;
    let offset = match &args["offset"] {
        Value::Null => 0,
        value => value.as_u64().filter(|n| *n <= 2 * 1024 * 1024).ok_or_else(|| AgentError::InvalidInput("无效 offset".into()))?,
    };
    let mut spec = entry.spec.clone();
    let write = offset == 0 && (save || !args["paperId"].is_null());
    spec.policy.is_write = write;
    spec.policy.is_sensitive = write;
    enforce_approval(&spec, ctx)?;
    ctx.cancel.check()?;
    args["saveToSession"] = json!(save);
    args["budget"] = json!(cap.min(10000).saturating_sub(if write { 1200 } else { 0 }));
    let handler = entry.read_handler.as_ref().ok_or_else(|| AgentError::InvalidInput("缺少网页处理器".into()))?;
    let page = handler(&args, ctx.session_id)?;
    ctx.cancel.check()?;
    if write { build_write_command(&spec, &page, ctx) } else { Ok(ToolOutcome::ReadOnly(page)) }
}
