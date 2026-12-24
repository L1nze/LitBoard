//! 三协议统一 SSE 增量流式累加器骨架：行解析、消息快照组装与 EOF 截断判定。

use crate::convert::{ChatMessage, TokenUsage, ToolCall, ToolFunctionCall};
use crate::error::AgentError;
use crate::protocol::ApiDialect;
use serde_json::Value;
use std::collections::HashMap;

/// 归一化后的增量流事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    /// 正文增量片段。
    Delta(String),
    /// 推理思考增量片段。
    ReasoningDelta(String),
    /// 首次收到某个工具调用名称。
    ToolCallStart(String),
    /// 收到协议显式结束信号（`[DONE]` / `response.completed` / `message_stop`）。
    Closed,
}

/// 流结束后的收尾判定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinishOutcome {
    /// 正常完整结束。
    Complete {
        /// 汇总后的助手消息。
        message: ChatMessage,
        /// 令牌消耗统计（若上游返回）。
        usage: Option<TokenUsage>,
        /// 结束原因（`stop` / `tool_calls` 等）。
        finish_reason: String,
    },
    /// 发生无 `[DONE]` 异常 EOF 或 `finish_reason=length` 截断，保留已生成内容并明确标出。
    Incomplete {
        /// 截断说明。
        reason: String,
        /// 已接收的部分消息。
        message: ChatMessage,
        /// 令牌消耗统计（若有）。
        usage: Option<TokenUsage>,
        /// 结束原因。
        finish_reason: String,
    },
}

#[derive(Debug, Default)]
pub(crate) struct ToolSlot {
    pub id: String,
    pub name: String,
    pub args: String,
    pub initial_args: Option<String>,
    pub block_stopped: bool,
    pub announced: bool,
}

impl ToolSlot {
    /// 合并参数碎片并保留非法字段的拒绝状态。
    pub(crate) fn push_arguments(&mut self, fragment: &Value) {
        self.initial_args = None;
        self.args.push_str(fragment.as_str().unwrap_or("\0"));
    }
}

/// 面向三种模型协议的统一 SSE 累加器。
#[derive(Debug)]
pub struct StreamAccumulator {
    pub(crate) dialect: ApiDialect,
    pub(crate) content: String,
    pub(crate) reasoning: String,
    pub(crate) slots: HashMap<String, ToolSlot>,
    pub(crate) slot_order: Vec<String>,
    pub(crate) item_alias: HashMap<String, String>,
    pub(crate) usage: Option<TokenUsage>,
    pub(crate) anthropic_in_tokens: u64,
    pub(crate) finish_reason: String,
    pub(crate) saw_closed: bool,
    pub(crate) emitted_any_delta: bool,
}

impl StreamAccumulator {
    /// 按协议形态初始化累加器。
    pub fn new(dialect: ApiDialect) -> Self {
        Self {
            dialect,
            content: String::new(),
            reasoning: String::new(),
            slots: HashMap::new(),
            slot_order: Vec::new(),
            item_alias: HashMap::new(),
            usage: None,
            anthropic_in_tokens: 0,
            finish_reason: String::new(),
            saw_closed: false,
            emitted_any_delta: false,
        }
    }

    /// 判断是否已经产出过正文、推理或工具片段（用于禁止已流出内容后自动重发）。
    pub fn has_emitted_content(&self) -> bool {
        self.emitted_any_delta
    }

    /// 喂入一行 SSE 文本，返回产生的归一化增量事件；遇到上游错误立即上抛 `AgentError::UpstreamError`。
    pub fn push_line(&mut self, line: &str) -> Result<Vec<StreamEvent>, AgentError> {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("data:") else { return Ok(Vec::new()) };
        let payload = rest.trim();
        if payload == "[DONE]" {
            self.saw_closed = true;
            return Ok(vec![StreamEvent::Closed]);
        }
        let Ok(json) = serde_json::from_str::<Value>(payload) else { return Ok(Vec::new()) };
        match self.dialect {
            ApiDialect::Chat => self.handle_chat_json(&json),
            ApiDialect::Responses => self.handle_responses_json(&json),
            ApiDialect::Messages => self.handle_messages_json(&json),
        }
    }

    /// 构造当前累积到的助手消息（即便流中断也可保留部分产物）。
    pub fn snapshot_message(&self) -> ChatMessage {
        let tool_calls: Vec<ToolCall> = self
            .slot_order
            .iter()
            .enumerate()
            .filter_map(|(idx, key)| self.slots.get(key).map(|s| (idx, s)))
            .filter(|(_, s)| !s.name.is_empty())
            .map(|(idx, s)| ToolCall {
                id: if s.id.is_empty() { format!("call_{idx}") } else { s.id.clone() },
                kind: "function".to_string(),
                function: ToolFunctionCall {
                    name: s.name.clone(),
                    arguments: self.snapshot_arguments(s),
                },
            })
            .collect();
        ChatMessage {
            role: "assistant".to_string(),
            content: self.content.clone(),
            reasoning: (!self.reasoning.is_empty()).then(|| self.reasoning.clone()),
            tool_calls,
            ..ChatMessage::default()
        }
    }

    /// 只从已收尾的块接收初始参数对象。
    fn snapshot_arguments(&self, slot: &ToolSlot) -> String {
        if let Some(args) = &slot.initial_args
            && (slot.block_stopped || (self.saw_closed && self.finish_reason == "tool_calls"))
        {
            return args.clone();
        }
        slot.args.clone()
    }

    /// 在 EOF 时收敛最终状态，检测缺失 `[DONE]` 或输出达到长度上限。
    pub fn finish(&self) -> FinishOutcome {
        let message = self.snapshot_message();
        let usage = self.usage.clone();
        let finish_reason = self.finish_reason.clone();
        if !self.saw_closed || finish_reason == "length" {
            let reason = if finish_reason == "length" {
                "模型输出达到长度上限，回复被截断".to_string()
            } else {
                "流在结束标记前发生异常 EOF 截断".to_string()
            };
            return FinishOutcome::Incomplete { reason, message, usage, finish_reason };
        }
        FinishOutcome::Complete { message, usage, finish_reason }
    }

    /// 获取或插入指定槽位并保持插入顺序。
    pub(crate) fn slot_mut(&mut self, key: &str) -> &mut ToolSlot {
        if !self.slots.contains_key(key) {
            self.slot_order.push(key.to_string());
            self.slots.insert(key.to_string(), ToolSlot::default());
        }
        self.slots.get_mut(key).expect("slot exists")
    }

    /// 解析 Responses 项别名。
    pub(crate) fn resolve_item_key(&self, item_id: &str) -> String {
        self.item_alias.get(item_id).cloned().unwrap_or_else(|| item_id.to_string())
    }
}
