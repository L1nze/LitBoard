//! 三协议（Chat / Responses / Anthropic Messages）SSE 帧分发处理实现。

use crate::convert::TokenUsage;
use crate::error::AgentError;
use crate::sse::{StreamAccumulator, StreamEvent};
use serde_json::Value;

impl StreamAccumulator {
    /// 处理 OpenAI Chat Completions JSON 帧。
    pub(crate) fn handle_chat_json(&mut self, json: &Value) -> Result<Vec<StreamEvent>, AgentError> {
        if let Some(err) = json.get("error") {
            let msg = err.get("message").and_then(Value::as_str).map(String::from).unwrap_or_else(|| err.to_string());
            return Err(AgentError::UpstreamError(msg));
        }
        let mut events = Vec::new();
        if let Some(usage) = parse_usage(json.get("usage")) {
            self.usage = Some(usage);
        }
        let Some(choice) = json.pointer("/choices/0") else { return Ok(events) };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason = reason.to_string();
        }
        let Some(delta) = choice.get("delta") else { return Ok(events) };
        self.push_chat_text_and_reasoning(delta, &mut events);
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            self.merge_chat_tool_calls(calls, &mut events);
        }
        Ok(events)
    }

    /// 累积 Chat 协议中的正文与推理增量。
    fn push_chat_text_and_reasoning(&mut self, delta: &Value, events: &mut Vec<StreamEvent>) {
        if let Some(text) = delta.get("content").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            self.content.push_str(text);
            self.emitted_any_delta = true;
            events.push(StreamEvent::Delta(text.to_string()));
        }
        let reasoning = delta.get("reasoning_content").or_else(|| delta.get("reasoning")).and_then(Value::as_str);
        if let Some(r) = reasoning.filter(|s| !s.is_empty()) {
            self.reasoning.push_str(r);
            self.emitted_any_delta = true;
            events.push(StreamEvent::ReasoningDelta(r.to_string()));
        }
    }

    /// 合并 Chat 协议中的工具调用碎片（`name` 覆盖而非重复拼接）。
    fn merge_chat_tool_calls(&mut self, calls: &[Value], events: &mut Vec<StreamEvent>) {
        for frag in calls {
            let idx = frag.get("index").and_then(Value::as_u64).unwrap_or(0);
            let key = format!("idx_{idx}");
            let slot = self.slot_mut(&key);
            if let Some(id) = frag.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                slot.id = id.to_string();
            }
            if let Some(name) = frag.pointer("/function/name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                slot.name = name.to_string();
            }
            if let Some(args) = frag.pointer("/function/arguments") {
                slot.push_arguments(args);
            }
            if !slot.name.is_empty() && !slot.announced {
                slot.announced = true;
                let announced = slot.name.clone();
                self.emitted_any_delta = true;
                events.push(StreamEvent::ToolCallStart(announced));
            }
        }
    }

    /// 处理 OpenAI Responses API JSON 帧。
    pub(crate) fn handle_responses_json(&mut self, json: &Value) -> Result<Vec<StreamEvent>, AgentError> {
        let ev_type = json.get("type").and_then(Value::as_str).unwrap_or("");
        if ev_type == "error" || ev_type == "response.failed" || (ev_type.is_empty() && json.get("error").is_some()) {
            let detail = json.get("error").or_else(|| json.pointer("/response/error"));
            let msg = detail.and_then(|d| d.get("message")).and_then(Value::as_str).unwrap_or("Responses API 返回失败");
            return Err(AgentError::UpstreamError(msg.to_string()));
        }
        let mut events = Vec::new();
        match ev_type {
            "response.output_text.delta" | "response.refusal.delta" => self.push_responses_text(json, false, &mut events),
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => self.push_responses_text(json, true, &mut events),
            "response.output_item.added" => self.handle_responses_item_added(json, &mut events),
            "response.function_call_arguments.delta" => {
                let key = self.resolve_item_key(json.get("item_id").and_then(Value::as_str).unwrap_or(""));
                self.slot_mut(&key).push_arguments(&json["delta"]);
            }
            "response.function_call_arguments.done" => {
                let key = self.resolve_item_key(json.get("item_id").and_then(Value::as_str).unwrap_or(""));
                self.slot_mut(&key).args = json.get("arguments").and_then(Value::as_str).unwrap_or_default().to_string();
            }
            "response.completed" | "response.incomplete" => {
                self.close_responses_stream(json, ev_type == "response.incomplete", &mut events);
            }
            _ => {}
        }
        Ok(events)
    }

    /// 接收正文或推理碎片。
    fn push_responses_text(&mut self, json: &Value, reasoning: bool, events: &mut Vec<StreamEvent>) {
        let Some(text) = json.get("delta").and_then(Value::as_str).filter(|s| !s.is_empty()) else { return };
        self.emitted_any_delta = true;
        if reasoning {
            self.reasoning.push_str(text);
            events.push(StreamEvent::ReasoningDelta(text.to_string()));
        } else {
            self.content.push_str(text);
            events.push(StreamEvent::Delta(text.to_string()));
        }
    }

    /// 登记 Responses API 新增的 `function_call` 槽位。
    fn handle_responses_item_added(&mut self, json: &Value, events: &mut Vec<StreamEvent>) {
        let Some(item) = json.get("item") else { return };
        if item.get("type").and_then(Value::as_str) != Some("function_call") {
            return;
        }
        let item_id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let call_id = item.get("call_id").and_then(Value::as_str).unwrap_or(item_id);
        let key = if !item_id.is_empty() { item_id } else { call_id }.to_string();
        if !item_id.is_empty() {
            self.item_alias.insert(item_id.to_string(), key.clone());
        }
        let slot = self.slot_mut(&key);
        slot.id = call_id.to_string();
        slot.name = item.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        slot.args = item.get("arguments").and_then(Value::as_str).unwrap_or("").to_string();
        if !slot.name.is_empty() && !slot.announced {
            slot.announced = true;
            let name = slot.name.clone();
            self.emitted_any_delta = true;
            events.push(StreamEvent::ToolCallStart(name));
        }
    }

    /// 收尾 Responses 流状态与用量。
    fn close_responses_stream(&mut self, json: &Value, incomplete: bool, events: &mut Vec<StreamEvent>) {
        if let Some(u) = parse_usage(json.pointer("/response/usage")) {
            self.usage = Some(u);
        }
        self.saw_closed = true;
        self.finish_reason = if incomplete {
            "length"
        } else if self.slots.values().any(|s| !s.name.is_empty()) {
            "tool_calls"
        } else {
            "stop"
        }
        .to_string();
        events.push(StreamEvent::Closed);
    }

    /// 处理 Anthropic Messages API JSON 帧。
    pub(crate) fn handle_messages_json(&mut self, json: &Value) -> Result<Vec<StreamEvent>, AgentError> {
        let ev_type = json.get("type").and_then(Value::as_str).unwrap_or("");
        if ev_type == "error" {
            let msg = json.pointer("/error/message").and_then(Value::as_str).unwrap_or("Anthropic 上游错误");
            return Err(AgentError::UpstreamError(msg.to_string()));
        }
        let mut events = Vec::new();
        match ev_type {
            "message_start" => {
                if let Some(u) = parse_usage(json.pointer("/message/usage")) {
                    self.anthropic_in_tokens = u.prompt_tokens;
                    self.usage = Some(u);
                }
            }
            "content_block_start" => self.handle_anthropic_block_start(json, &mut events),
            "content_block_delta" => self.handle_anthropic_delta(json, &mut events),
            "content_block_stop" => self.handle_anthropic_block_stop(json),
            "message_delta" => self.handle_anthropic_message_delta(json),
            "message_stop" => self.close_anthropic_stream(&mut events),
            _ => {}
        }
        Ok(events)
    }

    /// 收尾 Messages 流并归纳停止原因。
    fn close_anthropic_stream(&mut self, events: &mut Vec<StreamEvent>) {
        self.saw_closed = true;
        if self.finish_reason.is_empty() {
            self.finish_reason = if self.slots.values().any(|s| !s.name.is_empty()) { "tool_calls" } else { "stop" }.into();
        }
        events.push(StreamEvent::Closed);
    }

    /// 登记 Anthropic `tool_use` 块起始。
    fn handle_anthropic_block_start(&mut self, json: &Value, events: &mut Vec<StreamEvent>) {
        if json.pointer("/content_block/type").and_then(Value::as_str) != Some("tool_use") {
            return;
        }
        let key = format!("block_{}", json.get("index").and_then(Value::as_u64).unwrap_or(0));
        let slot = self.slot_mut(&key);
        slot.id = json.pointer("/content_block/id").and_then(Value::as_str).unwrap_or("").to_string();
        slot.name = json.pointer("/content_block/name").and_then(Value::as_str).unwrap_or("").to_string();
        slot.initial_args = json.pointer("/content_block/input").filter(|input| input.is_object()).map(Value::to_string);
        if !slot.name.is_empty() && !slot.announced {
            slot.announced = true;
            let name = slot.name.clone();
            self.emitted_any_delta = true;
            events.push(StreamEvent::ToolCallStart(name));
        }
    }

    /// 标记工具块已结束。
    fn handle_anthropic_block_stop(&mut self, json: &Value) {
        let key = format!("block_{}", json.get("index").and_then(Value::as_u64).unwrap_or(0));
        if let Some(slot) = self.slots.get_mut(&key) { slot.block_stopped = true; }
    }

    /// 处理 Anthropic `content_block_delta` 文本、思考和工具 JSON 碎片。
    fn handle_anthropic_delta(&mut self, json: &Value, events: &mut Vec<StreamEvent>) {
        let Some(delta) = json.get("delta") else { return };
        match delta.get("type").and_then(Value::as_str).unwrap_or("") {
            "text_delta" => {
                if let Some(t) = delta.get("text").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    self.content.push_str(t);
                    self.emitted_any_delta = true;
                    events.push(StreamEvent::Delta(t.to_string()));
                }
            }
            "thinking_delta" => {
                if let Some(r) = delta.get("thinking").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    self.reasoning.push_str(r);
                    self.emitted_any_delta = true;
                    events.push(StreamEvent::ReasoningDelta(r.to_string()));
                }
            }
            "input_json_delta" => {
                let key = format!("block_{}", json.get("index").and_then(Value::as_u64).unwrap_or(0));
                self.slot_mut(&key).push_arguments(&delta["partial_json"]);
            }
            _ => {}
        }
    }

    /// 处理 Anthropic `message_delta` 的停止原因与输出用量。
    fn handle_anthropic_message_delta(&mut self, json: &Value) {
        if let Some(stop) = json.pointer("/delta/stop_reason").and_then(Value::as_str) {
            self.finish_reason = match stop {
                "max_tokens" => "length",
                "tool_use" => "tool_calls",
                "end_turn" | "stop_sequence" | "refusal" => "stop",
                other => other,
            }
            .to_string();
        }
        if let Some(usage) = json.get("usage") {
            let prompt = usage.get("input_tokens").and_then(Value::as_u64).unwrap_or(self.anthropic_in_tokens);
            let completion = usage.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
            self.usage = Some(TokenUsage { prompt_tokens: prompt, completion_tokens: completion, estimated: false });
        }
    }
}

/// 统一解析 Chat / Responses / Anthropic 三种格式的用量字段。
fn parse_usage(val: Option<&Value>) -> Option<TokenUsage> {
    let u = val?;
    let prompt = u.get("prompt_tokens").or_else(|| u.get("input_tokens")).and_then(Value::as_u64);
    let completion = u.get("completion_tokens").or_else(|| u.get("output_tokens")).and_then(Value::as_u64);
    if prompt.is_none() && completion.is_none() {
        return None;
    }
    Some(TokenUsage {
        prompt_tokens: prompt.unwrap_or(0),
        completion_tokens: completion.unwrap_or(0),
        estimated: false,
    })
}
