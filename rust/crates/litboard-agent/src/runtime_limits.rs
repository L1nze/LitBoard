//! 按完整轮次裁请求，并从明确的上游限制恢复。

use crate::budget::{RequestBudget, estimate_tokens};
use crate::compact::estimate_messages_tokens;
use crate::convert::{ChatMessage, ToolDefinition};
use crate::error::AgentError;
use litboard_net::NetError;

/// 预留系统提示、工具定义和输出额度。
pub(super) fn trim_request(messages: &[ChatMessage], tools: &[ToolDefinition], budget: &RequestBudget) -> Vec<ChatMessage> {
    let system_end = messages.iter().take_while(|m| m.role == "system").count();
    let (system, history) = messages.split_at(system_end);
    let schema_tokens = if tools.is_empty() { 0 } else {
        estimate_tokens(&serde_json::to_string(tools).unwrap_or_default())
    };
    let input = budget.context_tokens.saturating_sub(u64::from(budget.max_output_tokens)
        + schema_tokens + estimate_messages_tokens(system)).max(1);
    let mut total = estimate_messages_tokens(history);
    let mut start = 0;
    let mut starts = crate::session_types::user_turn_indices(history);
    starts.next();
    for next in starts {
        if total <= input && history.len() - start <= budget.history_message_cap() { break; }
        total = total.saturating_sub(estimate_messages_tokens(&history[start..next]));
        start = next;
    }
    system.iter().chain(&history[start..]).cloned().collect()
}

/// 只解析可辨认的参数拒绝信息。
pub(super) fn limit_error(err: &AgentError) -> Option<&str> {
    match err {
        AgentError::Network(NetError::HttpStatus { status: 400 | 413 | 422, body_snippet, .. }) => Some(body_snippet),
        AgentError::UpstreamError(text) => Some(text),
        _ => None,
    }
}

/// 判断服务商是否明确拒绝上下文长度。
pub(super) fn context_overflow(text: &str) -> bool {
    let text = text.to_lowercase();
    ["context_length", "context length", "context window", "maximum context", "prompt is too long",
        "too many tokens", "request too large", "reduce the length", "上下文超", "上下文过长", "输入过长"]
        .iter().any(|cue| text.contains(cue))
}

/// 取得报文明示的输出参数上限。
pub(super) fn output_limit(text: &str) -> Option<u32> {
    let text = text.to_lowercase();
    let value = ["max_tokens", "max_output_tokens", "max_completion_tokens", "max tokens", "max output tokens"]
        .iter().find_map(|param| text.split_once(param).map(|(_, tail)| tail))?;
    find_range(value).or_else(|| find_bound(value)).or_else(|| {
        (!context_overflow(&text)).then(|| find_range(&text).or_else(|| find_bound(&text))).flatten()
    })
}

/// 读取以一为下界的显式范围。
fn find_range(text: &str) -> Option<u32> {
    let (_, tail) = text.split_once(['[', '(', '（'])?;
    let tail = tail.trim_start().strip_prefix('1')?.trim_start();
    let tail = tail.strip_prefix([',', '，', '、', '~', '～', '-'])?;
    let (digits, rest) = leading_digits(tail);
    rest.trim_start().starts_with([']', ')', '）']).then(|| digits.parse().ok()).flatten()
}

/// 读取有明确上界措辞的整数。
fn find_bound(text: &str) -> Option<u32> {
    ["less than or equal to", "maximum allowed value is", "maximum allowed is", "maximum value is",
        "maximum of", "maximum is", "maximum", "at most", "no more than", "no greater than", "不超过",
        "不得超过", "至多", "上限为", "上限是", "上限", "<=", "≤"]
        .iter().find_map(|cue| {
            let (_, value) = text.split_once(cue)?;
            leading_digits(value.trim_start_matches([' ', ':', '：'])).0.parse().ok()
        })
}

/// 分离十进制前缀与后续文本。
fn leading_digits(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    text.split_at(end)
}
