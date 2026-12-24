//! 注册本地文件工具，按解析后的目标检查权限。

#[path = "file_tools_paths.rs"]
mod paths;
#[path = "file_tools_schema.rs"]
mod schema;
#[path = "file_tools_search.rs"]
mod search;
#[path = "session_links.rs"]
pub mod session_links;
#[path = "file_tools_text.rs"]
mod text;
#[path = "file_tools_summary.rs"]
pub mod summary;

pub use schema::file_tool_definitions;

use crate::error::AgentError;
use crate::permissions::{ApprovalDecision, ToolSecurityPolicy, evaluate_permission};
use crate::{SessionStore, SharedTranscriptSlot, ToolExecutionContext, ToolRegistry};
use litboard_protocol::WorkspaceSnapshot;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 本地文件访问使用的宿主目录。
#[derive(Clone, Default)]
pub struct FileToolRoots {
    /// 可选的文档目录覆盖。
    pub documents: Option<PathBuf>,
    /// 可选的桌面目录覆盖。
    pub desktop: Option<PathBuf>,
    /// 需要审批的宿主管理目录。
    pub protected: Vec<PathBuf>,
}

struct FileTools {
    roots: FileToolRoots,
    workspace: Arc<WorkspaceSnapshot>,
    store: SessionStore,
    transcript: SharedTranscriptSlot,
    summary: Option<summary::SummarySave>,
}

/// 注册本地搜索、读取和编辑工具。
pub fn register_file_tools(
    registry: &mut ToolRegistry,
    roots: FileToolRoots,
    workspace: Arc<WorkspaceSnapshot>,
    store: SessionStore,
    transcript: SharedTranscriptSlot,
) {
    register(registry, FileTools { roots, workspace, store, transcript, summary: None });
}

/// 注册由宿主审批总结保存的文件工具。
pub fn register_file_tools_with_summary_save(
    registry: &mut ToolRegistry, roots: FileToolRoots, workspace: Arc<WorkspaceSnapshot>,
    store: SessionStore, transcript: SharedTranscriptSlot, intent: summary::SummaryIntent,
    submit: summary::SummarySaveHandler,
) {
    register(registry, FileTools { roots, workspace, store, transcript, summary: Some(summary::SummarySave { intent, submit }) });
}

/// 注册按真实目标检查权限的处理器。
fn register(registry: &mut ToolRegistry, tools: FileTools) {
    let tools = Arc::new(tools);
    let reader = Arc::clone(&tools);
    registry.register_file_tool("read_file", move |args, ctx| reader.read(args, ctx));
    let searcher = Arc::clone(&tools);
    registry.register_file_tool("search_files", move |args, ctx| searcher.search(args, ctx));
    registry.register_file_tool("edit_file", move |args, ctx| tools.edit(args, ctx));
}

impl FileTools {
    /// 读取路径或已登记的文本附件。
    fn read(&self, args: &Value, ctx: &mut ToolExecutionContext<'_>) -> Result<Value, AgentError> {
        let (path, attachment) = match optional(args, "path")? {
            Some(raw) => (self.roots.resolve(raw)?, false),
            None => (self.attachment_path(args)?, true),
        };
        let target = paths::Target::inspect(&path)?;
        let sensitive = self.roots.sensitive(&target);
        approve(ctx, "read_file", &target.path, false, sensitive)?;
        let offset = number(args, "offset", 0)?;
        if target.directory() && !attachment {
            return search::list_directory(&target.path, offset, &self.roots, ctx.permission_mode, sensitive);
        }
        text::read(&target.path, offset)
    }

    /// 在已审批的范围内查找文件与正文。
    fn search(&self, args: &Value, ctx: &mut ToolExecutionContext<'_>) -> Result<Value, AgentError> {
        let path = self.roots.resolve(optional(args, "path")?.unwrap_or("Documents"))?;
        let target = paths::Target::inspect(&path)?;
        let sensitive = self.roots.sensitive(&target);
        approve(ctx, "search_files", &target.path, false, sensitive)?;
        search::run(target, args, &self.roots, ctx, sensitive)
    }

    /// 路由总结保存或普通本地文件编辑。
    fn edit(&self, args: &Value, ctx: &mut ToolExecutionContext<'_>) -> Result<Value, AgentError> {
        if let Some(save) = &self.summary && let Some(request) = save.prepare(self, args, ctx)? {
            return (save.submit)(request, ctx);
        }
        self.edit_local(args, ctx)
    }

    /// 编辑本地文本并写入会话回执。
    fn edit_local(&self, args: &Value, ctx: &mut ToolExecutionContext<'_>) -> Result<Value, AgentError> {
        let _guard = text::WRITE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let session_output = args.get("useSessionFolder").and_then(Value::as_bool) == Some(true);
        let path = self.edit_path(args, ctx.session_id, session_output)?;
        let target = paths::Target::inspect(&path)?;
        if target.directory() || paths::protected_session_file(self.store.sessions_root(), &target.path)? {
            return Err(invalid("不能写入目录或会话保留文件"));
        }
        let sensitive = target.exists() || !paths::document(&target.path)
            || if session_output { paths::sensitive_name(target.name()) } else { self.roots.sensitive(&target) };
        approve(ctx, "edit_file", &target.path, true, sensitive)?;
        ctx.cancel.check()?;
        let content = self.edit_content(args)?;
        let mut result = text::edit(&target, args, &content)?;
        match self.store.record_file_output(ctx.session_id, ctx.turn_id, &target.path, session_output) {
            Ok(url) => {
                result["openLink"] = url.into();
                result["fileName"] = target.name().into();
            }
            Err(error) => result["linkError"] = error.to_string().into(),
        }
        Ok(result)
    }

    /// 验证编辑文件的明确目标。
    fn edit_path(&self, args: &Value, session: &str, session_output: bool) -> Result<PathBuf, AgentError> {
        if !session_output {
            let path = optional(args, "path")?.filter(|s| !s.trim().is_empty())
                .ok_or_else(|| invalid("请先指定保存文件夹及文件名，或选择会话文件夹并提供 fileName"))?;
            return self.roots.resolve(path);
        }
        if optional(args, "path")?.is_some() {
            return Err(invalid("请在 path 与 useSessionFolder 中选择一种"));
        }
        let name = required(args, "fileName")?;
        if !paths::valid_name(name) || paths::reserved_session_name(name) {
            return Err(invalid("会话文件名无效或与内建文件重名"));
        }
        paths::Target::inspect(self.store.sessions_root())?;
        let entry = self.store.find_entry(session)?;
        Ok(self.store.sessions_root().join(entry.dir).join(name))
    }

    /// 按活动文献和附件标识定位文件。
    fn attachment_path(&self, args: &Value) -> Result<PathBuf, AgentError> {
        let paper = required(args, "paperId")?;
        let id = required(args, "attachmentId")?;
        self.workspace.papers.iter().find(|p| p.id.as_str() == paper && p.deleted_at.is_none())
            .and_then(|p| p.attachments.iter().find(|a| a.id.as_str() == id))
            .map(|a| PathBuf::from(&a.path)).filter(|p| p.is_absolute())
            .ok_or_else(|| AgentError::NotFound("未找到已登记的本机附件".into()))
    }

    /// 提取新文本或最近的完整答复。
    fn edit_content(&self, args: &Value) -> Result<String, AgentError> {
        match optional(args, "contentFrom")? {
            None => Ok(optional(args, "newText")?.ok_or_else(|| invalid("缺少 newText"))?.into()),
            Some("previous_answer") => self.transcript.lock().unwrap_or_else(|err| err.into_inner())
                .iter().rev().find(|m| m.role == "assistant" && m.tool_calls.is_empty() && !m.content.trim().is_empty())
                .map(|m| m.content.clone()).ok_or_else(|| invalid("当前会话没有可保存的答复")),
            Some(_) => Err(invalid("contentFrom 仅支持 previous_answer")),
        }
    }
}

/// 按实际访问范围检查单次审批。
fn approve(
    ctx: &mut ToolExecutionContext<'_>, tool: &str, path: &Path, write: bool, sensitive: bool,
) -> Result<(), AgentError> {
    let policy = ToolSecurityPolicy { is_write: write, is_network: false, is_sensitive: sensitive };
    let decision = evaluate_permission(ctx.permission_mode, policy);
    let granted = ctx.approvals.consume(ctx.session_id, ctx.turn_id, ctx.call_id, tool);
    if matches!(decision, ApprovalDecision::RequiresApproval(_)) && !granted {
        let operation = if write { "写入" } else { "访问" };
        return Err(AgentError::ApprovalRequired {
            tool: tool.into(), reason: format!("{operation}本地路径 {}", paths::display_path(path)),
        });
    }
    Ok(())
}

/// 读取可选的字符串参数。
fn optional<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, AgentError> {
    args.get(key).map(|v| v.as_str().ok_or_else(|| invalid(format!("{key} 必须是字符串")))).transpose()
}

/// 读取必填的非空字符串。
fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, AgentError> {
    optional(args, key)?.filter(|v| !v.is_empty()).ok_or_else(|| invalid(format!("缺少 {key}")))
}

/// 读取非负整数参数。
fn number(args: &Value, key: &str, default: usize) -> Result<usize, AgentError> {
    args.get(key).map(|v| {
        v.as_u64().and_then(|x| usize::try_from(x).ok()).ok_or_else(|| invalid(format!("{key} 必须是非负整数")))
    }).unwrap_or(Ok(default))
}

/// 构造参数校验错误。
fn invalid(message: impl Into<String>) -> AgentError {
    AgentError::InvalidInput(message.into())
}

/// 预览唯一替换片段，不额外读取文件。
pub(crate) fn preview(args: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (key, prefix) in [("oldText", "-"), ("newText", "+")] {
        if let Some(text) = args[key].as_str() {
            for line in text.lines().take(3) {
                let snippet: String = line.chars().take(72).collect();
                let tail = if snippet.len() < line.len() { "…" } else { "" };
                out.push(format!("{prefix} {snippet}{tail}"));
            }
            if text.lines().nth(3).is_some() { out.push(format!("{prefix} …")); }
        }
    }
    if args["contentFrom"] == "previous_answer" { out.push("+ 上一条助手答复".into()); }
    out
}

/// 验证替换与新建预览。
#[test]
fn edit_preview() {
    let lines = preview(&serde_json::json!({"newText": "汉🧪".repeat(500_000)}));
    assert_eq!(lines[0].chars().count(), 75);
    assert!(lines[0].ends_with('…'));
    assert_eq!(preview(&serde_json::json!({"oldText":"甲","newText":"乙"})), ["- 甲","+ 乙"]);
    assert_eq!(preview(&serde_json::json!({"newText":"文档"})), ["+ 文档"]);
}
