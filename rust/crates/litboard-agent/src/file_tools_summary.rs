//! 将文件写入请求绑定到真人保存意图和可核验论文。

use super::{FileTools, invalid, optional, paths, text};
use crate::{AgentError, AgentTurnOutcome, ChatMessage, ToolExecutionContext};
use serde_json::Value;
use std::sync::Arc;

#[path = "file_tools_summary_target.rs"]
mod target;
pub use target::{FrozenTextTarget, managed_summary_dir, record_summary_attachment};

/// 宿主在发送时冻结的用户输入和选中文献。
#[derive(Clone)]
pub struct SummaryIntent {
    /// 本轮真实输入，未拼接附件或阅读上下文。
    pub request: String,
    /// 本轮初始上下文中的文献身份。
    pub focused_paper: Option<String>,
}

/// 可提交给主线程审批的实际保存目标。
#[derive(Clone)]
pub enum SaveDestination {
    /// 绑定到已核验文献。
    Paper(String),
    /// 用户消息明确指定的路径。
    Path(String),
    /// 用户明确指定当前会话位置。
    Session,
    /// 由用户选择位置。
    Choose,
}

/// 经工具校验的保存提案。
pub struct SummarySaveRequest {
    /// 文本内容。
    pub text: String,
    /// 文档文件名。
    pub name: String,
    /// 真实目标或等待位置选择。
    pub destination: SaveDestination,
}

/// 宿主负责位置选择和独立写入批准。
pub type SummarySaveHandler = Arc<dyn Fn(SummarySaveRequest, &ToolExecutionContext<'_>) -> Result<Value, AgentError> + Send + Sync>;

impl SummaryIntent {
    /// 精读完整作答后补上独立保存询问。
    pub fn add_save_offer(&self, outcome: &mut AgentTurnOutcome) {
        if outcome.aborted || outcome.partial || outcome.error_text.is_some()
            || declines(&self.request) || explicit_save(&self.request) { return; }
        let read_paper = outcome.generated_messages.iter().any(|m| m.name.as_deref() == Some("summarize_paper")
            && crate::plan::is_successful_tool_result(m));
        let Some(answer) = outcome.generated_messages.last_mut().filter(|m| m.role == "assistant" && m.tool_calls.is_empty()) else { return };
        let body = answer.content.trim_end();
        if body.is_empty() || (!read_paper && !(summary_request(&self.request) && body.chars().count() >= 120))
            || strip_offer(body) != body { return; }
        if body.lines().last().is_some_and(|line| {
            (line.contains('？') || line.contains('?')) && explicit_save(line)
        }) { return; }
        answer.content.push_str(if self.request.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) {
            "\n\n是否保存？"
        } else { "\n\nWould you like to save this summary?" });
    }
}

pub(super) struct SummarySave {
    pub intent: SummaryIntent,
    pub submit: SummarySaveHandler,
}

impl SummarySave {
    /// 判断是否需要进入宿主总结保存流程。
    pub(super) fn prepare(&self, tools: &FileTools, args: &Value, ctx: &ToolExecutionContext<'_>) -> Result<Option<SummarySaveRequest>, AgentError> {
        let messages = tools.transcript.lock().unwrap_or_else(|e| e.into_inner());
        let input = self.intent.request.trim();
        let turn = messages.iter().filter(|m| m.turn_id.as_deref() == Some(ctx.turn_id)).collect::<Vec<_>>();
        let summary = summary_request(input) || turn.iter().any(|m| m.name.as_deref() == Some("summarize_paper"));
        if turn.iter().any(|m| m.name.as_deref() == Some("edit_file")
            && serde_json::from_str::<Value>(&m.content).is_ok_and(|v| v["denied"] == true)) {
            return Err(invalid("用户已取消本轮保存"));
        }
        let previous = previous_answer(&messages, ctx.turn_id);
        let offered = previous.is_some_and(|m| strip_offer(&m.content) != m.content);
        let explicit = explicit_save(input);
        let refused = declines(input) || (offered && refuses_offer(input));
        let copy = args["contentFrom"] == "previous_answer" || (offered && (accepts_offer(input) || !summary && explicit));
        let managed = args.get("paperId").is_some();
        let replacement = args.get("oldText").is_some() || args.get("revision").is_some() || args["operation"] == "replace";
        if !(summary || managed || copy || offered && refused || explicit && !replacement) { return Ok(None); }
        if refused || !(explicit || (offered && accepts_offer(input))) {
            return Err(invalid("请先在对话中展示完整总结，等待用户明确要求保存"));
        }
        if replacement { return Err(invalid("总结保存只支持新建文本")); }
        let prior = if copy { Some(previous.ok_or_else(|| invalid("当前会话没有可保存的完整答复"))?) } else { None };
        let source_turn = prior.and_then(|m| m.turn_id.as_deref()).unwrap_or(ctx.turn_id);
        let paper = self.bound_paper(tools, &messages, source_turn, ctx.turn_id)?;
        let destination = save_destination(args, input, paper.as_deref())?;
        let name = summary_name(args, summary || offered || matches!(destination, SaveDestination::Paper(_)))?;
        let body = prior.map_or_else(|| required_text(args), |m| Ok(strip_offer(&m.content)))?;
        text::check_text(body)?;
        Ok(Some(SummarySaveRequest { text: body.to_owned(), name, destination }))
    }

    /// 从实际成功的精读结果或用户选中项取身份。
    fn bound_paper(&self, tools: &FileTools, messages: &[ChatMessage], source_turn: &str, current: &str) -> Result<Option<String>, AgentError> {
        let valid = crate::plan::valid_evidence_ids(messages);
        let mut candidates = messages.iter().filter(|m| m.turn_id.as_deref() == Some(source_turn)
            && m.name.as_deref() == Some("summarize_paper") && m.tool_call_id.as_ref().is_some_and(|id| valid.contains(id)))
            .filter_map(|m| {
                let val = serde_json::from_str::<Value>(&m.content).ok()?;
                (val["origin"] == "library").then(|| val["paperId"].as_str().map(str::to_owned)).flatten()
            });
        let initial = self.intent.request.to_ascii_lowercase();
        let focused = ["这篇", "本文", "当前论文", "当前文献", "this paper", "this article"];
        let ids = mentioned_ids(&self.intent.request);
        let mut requested = tools.workspace.papers.iter().filter(|p| p.deleted_at.is_none() && ids.contains(p.id.as_str()));
        let explicit = requested.next().map(|p| p.id.as_str());
        if requested.next().is_some() { return Err(invalid("用户请求包含多篇文献，请分别明确目标")); }
        let frozen = explicit.or_else(|| {
            (source_turn == current && focused.iter().any(|term| initial.contains(term)))
                .then_some(self.intent.focused_paper.as_deref()).flatten()
        });
        if let Some(paper) = candidates.next() {
            if frozen.is_some_and(|id| id != paper) { return Err(invalid("精读文献与用户选定的文献不一致")); }
            return Ok(candidates.all(|p| p == paper).then_some(paper));
        }
        Ok(frozen.map(str::to_owned))
    }
}

/// 仅按完整文献标识匹配用户原文。
fn mentioned_ids(input: &str) -> std::collections::HashSet<&str> {
    input.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_')).filter(|s| !s.is_empty()).collect()
}

/// 只从真实输入取明确目的地。
fn save_destination(args: &Value, input: &str, paper: Option<&str>) -> Result<SaveDestination, AgentError> {
    if let Some(path) = optional(args, "path")?.filter(|s| !s.trim().is_empty())
        && mentions_path(input, path) {
        return Ok(SaveDestination::Path(path.into()));
    }
    let lower = input.to_ascii_lowercase();
    if ["会话文件夹", "会话目录", "session folder", "session directory"].iter().any(|s| lower.contains(s)) {
        return Ok(SaveDestination::Session);
    }
    if ["选择目录", "其他目录", "其他文件夹", "另选目录", "choose a folder", "another folder"].iter().any(|s| lower.contains(s)) {
        return Ok(SaveDestination::Choose);
    }
    if let Some(paper) = paper {
        if optional(args, "paperId")?.is_some_and(|candidate| candidate != paper) {
            return Err(invalid("模型提供的论文 ID 与已核验目标不一致"));
        }
        return Ok(SaveDestination::Paper(paper.into()));
    }
    if optional(args, "paperId")?.is_some() { return Err(invalid("无法唯一核验论文身份，请用户明确条目或改选保存目录")); }
    Ok(SaveDestination::Choose)
}

/// 确认路径完整出现在用户原文中。
fn mentions_path(input: &str, candidate: &str) -> bool {
    let input = input.replace('\\', "/");
    let candidate = candidate.replace('\\', "/");
    input.match_indices(&candidate).any(|(start, part)| {
        let path_char = |c: char| c.is_ascii_alphanumeric() || "_-/.:".contains(c);
        let before = input[..start].chars().next_back().is_none_or(|c| !path_char(c));
        let after = input[start + part.len()..].chars().next().is_none_or(|c| c.is_whitespace() || "，。！？、；’”》`\"'".contains(c));
        before && after
    })
}

/// 限制总结的文件名及文本扩展名。
pub(super) fn summary_name(args: &Value, paper: bool) -> Result<String, AgentError> {
    let name = optional(args, "fileName")?.unwrap_or(if paper { "论文总结.md" } else { "调研报告.md" });
    validate_name(name)?;
    Ok(name.into())
}

/// 拒绝敏感和保留名称及非文本扩展名。
pub(super) fn validate_name(name: &str) -> Result<(), AgentError> {
    if !paths::valid_name(name) || paths::reserved_session_name(name) || paths::sensitive_name(name)
        || !paths::document(std::path::Path::new(name)) {
        return Err(invalid("保存名称必须为有效的普通文本文件名"));
    }
    Ok(())
}

/// 识别正在进行的论文精读。
fn summary_request(input: &str) -> bool {
    let text = input.to_ascii_lowercase();
    text.contains("精读") || (["论文", "这篇", "文章", "paper", "article"].iter().any(|s| text.contains(s))
        && ["总结", "解读", "summarize", "summarise", "summary"].iter().any(|s| text.contains(s)))
}

/// 识别用户明确的保存或导出请求。
fn explicit_save(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    ["保存", "另存", "导出", "落盘", "写入", "写到", "存为", "挂到", "作为附件", "附件保存",
        "save ", "export ", "attach ", "write to "].iter().any(|s| lower.contains(s))
}

/// 识别用户要求只展示或拒绝写入。
fn declines(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    ["不要保存", "不许保存", "别保存", "不保存", "不需要保存", "无需保存", "不用保存", "只在对话",
        "仅在对话", "不要导出", "别导出", "不要写入", "do not save", "don't save", "without saving"]
        .iter().any(|s| lower.contains(s))
}

/// 识别对保存询问的简短拒绝。
fn refuses_offer(input: &str) -> bool {
    let bare = input.trim_end_matches(|c: char| c.is_whitespace() || "。！,.!".contains(c)).to_ascii_lowercase();
    matches!(bare.as_str(), "不" | "不了" | "不用" | "不用了" | "算了" | "no" | "no thanks")
}

/// 识别对上一条保存询问的肯定回复。
fn accepts_offer(input: &str) -> bool {
    let bare = input.trim_end_matches(|c: char| c.is_whitespace() || "。！,.!".contains(c)).to_ascii_lowercase();
    matches!(bare.as_str(), "是" | "是的" | "好的" | "好" | "可以" | "确认" | "确定" | "保存" | "存吧" | "yes" | "ok" | "sure" | "save it")
}

/// 仅选上一轮已完整结束的助手答复。
fn previous_answer<'a>(messages: &'a [ChatMessage], current: &str) -> Option<&'a ChatMessage> {
    let mut failed = std::collections::HashSet::new();
    for message in messages.iter().rev().filter(|m| m.turn_id.as_deref() != Some(current)) {
        if message.role == "error" { failed.insert(&message.turn_id); }
        if message.role == "assistant" && message.tool_calls.is_empty() && !message.content.trim().is_empty() {
            return (!failed.contains(&message.turn_id) && !message.content.starts_with("### 上下文压缩摘要"))
                .then_some(message);
        }
    }
    None
}

/// 移除末尾独立的保存询问。
fn strip_offer(body: &str) -> &str {
    if let Some((text, offer)) = body.trim_end().rsplit_once('\n') {
        let offer = offer.trim_matches(|c: char| c.is_whitespace() || "*_".contains(c));
        if ["是否保存？", "是否保存?", "需要保存吗？", "Would you like to save this summary?"]
            .iter().any(|s| offer.eq_ignore_ascii_case(s)) { return text.trim_end(); }
    }
    body
}

/// 读取需要保存的非空正文。
fn required_text(args: &Value) -> Result<&str, AgentError> {
    optional(args, "newText")?.filter(|text| !text.trim().is_empty()).ok_or_else(|| invalid("缺少总结正文"))
}
