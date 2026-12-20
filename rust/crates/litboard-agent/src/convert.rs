//! 规范化消息模型与三协议请求体转换（OpenAI Chat / Responses / Anthropic Messages）。

pub use crate::messages::{
    ChatMessage, ChatRequest, MessageMedia, TokenUsage, ToolCall, ToolDefinition, ToolFunctionCall,
};
use crate::plan::tool_alias_map;
use crate::protocol::{ApiDialect, DEFAULT_MAX_TOKENS, model_tail};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// 将统一内部请求转换为目标协议形态的 JSON 请求体。
pub fn convert_request_body(req: &ChatRequest, dialect: ApiDialect) -> Value {
    match dialect {
        ApiDialect::Chat => to_chat_body(req),
        ApiDialect::Responses => to_responses_body(req),
        ApiDialect::Messages => to_messages_body(req),
    }
}

/// 判断是否属于 OpenAI 推理系列模型（要求 `max_completion_tokens`）。
fn is_openai_reasoning_model(model: &str) -> bool {
    let tail = model_tail(model);
    tail.starts_with("gpt-5")
        || tail.starts_with("gpt5")
        || tail.starts_with("gpt-6")
        || (tail.starts_with('o') && tail.as_bytes().get(1).is_some_and(|b| b.is_ascii_digit()))
}

/// 转换为 OpenAI Chat Completions 请求体。
fn to_chat_body(req: &ChatRequest) -> Value {
    let mut obj = Map::new();
    if !req.model.is_empty() {
        obj.insert("model".to_string(), json!(req.model));
    }
    obj.insert("stream".to_string(), json!(req.stream));
    if let Some(max_tok) = req.max_tokens.filter(|&v| v > 0) {
        let key = if is_openai_reasoning_model(&req.model) {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        obj.insert(key.to_string(), json!(max_tok));
    }
    if let Some(effort) = &req.reasoning_effort {
        obj.insert("reasoning_effort".to_string(), json!(effort));
    }
    let (aliases, _) = tool_alias_map(&req.messages);
    let msgs: Vec<Value> = req.messages.iter().map(|m| chat_msg_json(m, req.replay_reasoning, &aliases)).collect();
    obj.insert("messages".to_string(), Value::Array(msgs));
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": { "name": t.name, "description": t.description, "parameters": t.parameters }
                })
            })
            .collect();
        obj.insert("tools".to_string(), Value::Array(tools));
    }
    Value::Object(obj)
}

/// 编码单条 OpenAI Chat 消息（支持多模态图片块、回放思考与 `[cN]` 工具证据前缀）。
fn chat_msg_json(msg: &ChatMessage, replay_reasoning: bool, aliases: &HashMap<String, String>) -> Value {
    let mut obj = Map::new();
    obj.insert("role".to_string(), json!(msg.role));
    if msg.role == "user" && !msg.media.is_empty() {
        let mut parts = Vec::new();
        if !msg.content.is_empty() {
            parts.push(json!({ "type": "text", "text": msg.content }));
        }
        for m in &msg.media {
            parts.push(json!({ "type": "image_url", "image_url": { "url": format!("data:{};base64,{}", m.mime, m.data_base64) } }));
        }
        obj.insert("content".to_string(), Value::Array(parts));
    } else {
        obj.insert("content".to_string(), json!(tagged_tool_content(msg, aliases)));
    }
    if replay_reasoning && let Some(r) = &msg.reasoning {
        obj.insert("reasoning_content".to_string(), json!(r));
    }
    if !msg.tool_calls.is_empty() {
        obj.insert("tool_calls".to_string(), serde_json::to_value(&msg.tool_calls).unwrap_or(json!([])));
    }
    if let Some(cid) = &msg.tool_call_id {
        obj.insert("tool_call_id".to_string(), json!(cid));
    }
    if let Some(name) = &msg.name {
        obj.insert("name".to_string(), json!(name));
    }
    Value::Object(obj)
}

/// 转换为 OpenAI Responses API 请求体（`store: false`、`instructions` 与扁平 `tools`）。
fn to_responses_body(req: &ChatRequest) -> Value {
    let mut obj = Map::new();
    obj.insert("store".to_string(), json!(false));
    obj.insert("stream".to_string(), json!(req.stream));
    if !req.model.is_empty() {
        obj.insert("model".to_string(), json!(req.model));
    }
    if let Some(max_tok) = req.max_tokens.filter(|&v| v > 0) {
        obj.insert("max_output_tokens".to_string(), json!(max_tok));
    }
    if let Some(effort) = &req.reasoning_effort {
        obj.insert("reasoning".to_string(), json!({ "effort": effort }));
    }
    let (instructions, input) = split_responses_input(&req.messages);
    if !instructions.is_empty() {
        obj.insert("instructions".to_string(), json!(instructions));
    }
    obj.insert("input".to_string(), Value::Array(input));
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| json!({ "type": "function", "name": t.name, "description": t.description, "parameters": t.parameters }))
            .collect();
        obj.insert("tools".to_string(), Value::Array(tools));
    }
    Value::Object(obj)
}

/// 将系统提示提取到 `instructions`，其余消息转换为 Responses `input` 项（含多模态图片与 `[cN]`）。
fn split_responses_input(messages: &[ChatMessage]) -> (String, Vec<Value>) {
    let (aliases, _) = tool_alias_map(messages);
    let mut systems = Vec::new();
    let mut input = Vec::new();
    for msg in messages {
        match msg.role.as_str() {
            "system" => systems.push(msg.content.as_str()),
            "tool" => input.push(json!({
                "type": "function_call_output",
                "call_id": msg.tool_call_id.as_deref().unwrap_or(""),
                "output": tagged_tool_content(msg, &aliases)
            })),
            "assistant" => {
                if !msg.content.is_empty() {
                    input.push(json!({ "role": "assistant", "content": msg.content }));
                }
                for call in &msg.tool_calls {
                    input.push(json!({
                        "type": "function_call", "call_id": call.id, "name": call.function.name,
                        "arguments": if call.function.arguments.is_empty() { "{}" } else { &call.function.arguments }
                    }));
                }
            }
            _ => input.push(responses_user_item(msg)),
        }
    }
    (systems.join("\n\n"), input)
}

/// 构造 Responses API 用户输入项（无图片时直接用字符串，有图片时组装 `input_text`/`input_image` 数组）。
fn responses_user_item(msg: &ChatMessage) -> Value {
    if msg.media.is_empty() {
        return json!({ "role": "user", "content": msg.content });
    }
    let mut parts = Vec::new();
    if !msg.content.is_empty() {
        parts.push(json!({ "type": "input_text", "text": msg.content }));
    }
    for m in &msg.media {
        parts.push(json!({ "type": "input_image", "image_url": format!("data:{};base64,{}", m.mime, m.data_base64) }));
    }
    json!({ "role": "user", "content": parts })
}

/// 转换为 Anthropic Messages 请求体（顶层 `system`、相邻同角色合并与必填 `max_tokens`）。
fn to_messages_body(req: &ChatRequest) -> Value {
    let mut obj = Map::new();
    obj.insert("stream".to_string(), json!(req.stream));
    obj.insert("max_tokens".to_string(), json!(req.max_tokens.filter(|&v| v > 0).unwrap_or(DEFAULT_MAX_TOKENS)));
    if !req.model.is_empty() {
        obj.insert("model".to_string(), json!(req.model));
    }
    if model_tail(&req.model).starts_with("claude-")
        && let Some(effort) = &req.reasoning_effort
    {
        obj.insert("output_config".to_string(), json!({ "effort": effort }));
    }
    let (system, messages) = build_anthropic_messages(&req.messages);
    if !system.is_empty() {
        obj.insert("system".to_string(), json!(system));
    }
    obj.insert("messages".to_string(), Value::Array(messages));
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.parameters }))
            .collect();
        obj.insert("tools".to_string(), Value::Array(tools));
    }
    Value::Object(obj)
}

/// 构建 Anthropic 交替角色消息数组，将 `tool` 结果与图片块并入 `user` 块。
fn build_anthropic_messages(messages: &[ChatMessage]) -> (String, Vec<Value>) {
    let (aliases, _) = tool_alias_map(messages);
    let mut systems = Vec::new();
    let mut grouped: Vec<(String, Vec<Value>)> = Vec::new();
    for msg in messages {
        match msg.role.as_str() {
            "system" => systems.push(msg.content.as_str()),
            "tool" => push_role_blocks(&mut grouped, "user", vec![json!({
                "type": "tool_result", "tool_use_id": msg.tool_call_id.as_deref().unwrap_or(""),
                "content": tagged_tool_content(msg, &aliases)
            })]),
            "assistant" => push_role_blocks(&mut grouped, "assistant", anthropic_assistant_blocks(msg)),
            _ => push_role_blocks(&mut grouped, "user", anthropic_user_blocks(msg)),
        }
    }
    let out = grouped.into_iter().map(|(role, content)| json!({ "role": role, "content": content })).collect();
    (systems.join("\n\n"), out)
}

/// 组装 Anthropic 助手文本与 `tool_use` 内容块。
fn anthropic_assistant_blocks(msg: &ChatMessage) -> Vec<Value> {
    let mut blocks = Vec::new();
    if !msg.content.is_empty() {
        blocks.push(json!({ "type": "text", "text": msg.content }));
    }
    for call in &msg.tool_calls {
        let parsed: Value = serde_json::from_str(&call.function.arguments).unwrap_or_else(|_| json!({}));
        blocks.push(json!({ "type": "tool_use", "id": call.id, "name": call.function.name, "input": parsed }));
    }
    blocks
}

/// 组装 Anthropic 用户文本与 Base64 `image` 多模态内容块。
fn anthropic_user_blocks(msg: &ChatMessage) -> Vec<Value> {
    let mut blocks = Vec::new();
    if !msg.content.is_empty() {
        blocks.push(json!({ "type": "text", "text": msg.content }));
    }
    for m in &msg.media {
        blocks.push(json!({ "type": "image", "source": { "type": "base64", "media_type": m.mime, "data": m.data_base64 } }));
    }
    blocks
}

/// 为工具返回结果自动加注 `[cN]` 短证据编号前缀（供 `update_research_plan` 准确引用）。
fn tagged_tool_content(msg: &ChatMessage, aliases: &HashMap<String, String>) -> String {
    if msg.role == "tool"
        && let Some(cid) = &msg.tool_call_id
        && let Some(alias) = aliases.get(cid)
        && !msg.content.starts_with(&format!("[{alias}]"))
    {
        return format!("[{alias}] {}", msg.content);
    }
    msg.content.clone()
}

/// 合并相邻同角色的内容块。
fn push_role_blocks(grouped: &mut Vec<(String, Vec<Value>)>, role: &str, blocks: Vec<Value>) {
    if blocks.is_empty() {
        return;
    }
    if let Some((last_role, last_blocks)) = grouped.last_mut()
        && last_role == role
    {
        last_blocks.extend(blocks);
        return;
    }
    grouped.push((role.to_string(), blocks));
}
