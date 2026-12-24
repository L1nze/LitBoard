//! 规范化消息模型与三协议请求体转换（OpenAI Chat / Responses / Anthropic Messages）。

pub use crate::messages::{
    ChatMessage, ChatRequest, MessageMedia, TokenUsage, ToolCall, ToolDefinition, ToolFunctionCall,
};
use crate::error::AgentError;
use crate::plan::tool_alias_map;
use crate::protocol::{ApiDialect, DEFAULT_MAX_TOKENS, model_tail};
use serde_json::{Map, Value, json};
use std::{borrow::Cow, collections::HashMap};

#[path = "convert_vision.rs"]
mod vision;

const REJECTED_ARGUMENTS_KEY: &str = "_litboard_invalid_arguments";

/// 仅接收完整的工具参数对象。
pub(crate) fn parse_tool_arguments(raw: &str) -> Result<Value, AgentError> {
    serde_json::from_str::<Map<String, Value>>(raw).ok()
        .filter(|args| !args.contains_key(REJECTED_ARGUMENTS_KEY))
        .map(Value::Object)
        .ok_or_else(|| AgentError::InvalidInput("工具参数缺失或不是完整的 JSON 对象，本次未执行。请重新发起调用并提供完整参数".into()))
}

/// 生成供模型配对失败回执的占位对象。
fn rejected_arguments() -> Value {
    json!({ (REJECTED_ARGUMENTS_KEY): true })
}

/// 回传坏调用时隐藏残缺参数原文。
fn wire_tool_arguments(raw: &str) -> Cow<'_, str> {
    if parse_tool_arguments(raw).is_ok() { Cow::Borrowed(raw) } else { Cow::Owned(rejected_arguments().to_string()) }
}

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
    obj.insert("messages".to_string(), Value::Array(vision::chat_messages(&req.messages, req.replay_reasoning, &aliases)));
    if !req.tools.is_empty() {
        obj.insert("tools".to_string(), Value::Array(req.tools.iter().map(chat_tool).collect()));
    }
    Value::Object(obj)
}

/// 编码 Chat 工具定义的函数包装。
fn chat_tool(tool: &ToolDefinition) -> Value {
    json!({"type":"function","function":{"name":tool.name,"description":tool.description,"parameters":tool.parameters}})
}

/// 编码 Chat 角色、独立图片块和工具证据。
fn chat_msg_json(msg: &ChatMessage, replay_reasoning: bool, aliases: &HashMap<String, String>) -> Value {
    let mut obj = Map::new();
    obj.insert("role".to_string(), json!(msg.role));
    if msg.role == "user" && !msg.media.is_empty() {
        let mut parts = Vec::new();
        if !msg.content.is_empty() {
            parts.push(json!({ "type": "text", "text": msg.content }));
        }
        parts.extend(vision::media_blocks(&msg.media, "text", vision::tool_image_labels(msg), |m| {
            json!({ "type": "image_url", "image_url": { "url": format!("data:{};base64,{}", m.mime, m.data_base64) } })
        }));
        obj.insert("content".to_string(), Value::Array(parts));
    } else {
        obj.insert("content".to_string(), json!(tagged_tool_content(msg, aliases)));
    }
    if replay_reasoning && let Some(r) = &msg.reasoning {
        obj.insert("reasoning_content".to_string(), json!(r));
    }
    if !msg.tool_calls.is_empty() {
        obj.insert("tool_calls".to_string(), Value::Array(msg.tool_calls.iter().map(chat_tool_call).collect()));
    }
    if let Some(cid) = &msg.tool_call_id {
        obj.insert("tool_call_id".to_string(), json!(cid));
    }
    if let Some(name) = &msg.name {
        obj.insert("name".to_string(), json!(name));
    }
    Value::Object(obj)
}

/// 编码调用编号和可回传的参数。
fn chat_tool_call(call: &ToolCall) -> Value {
    json!({"id":call.id,"type":call.kind,"function":{"name":call.function.name,
        "arguments":wire_tool_arguments(&call.function.arguments)}})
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

/// 编码 Responses 的系统指令、工具和图像项。
fn split_responses_input(messages: &[ChatMessage]) -> (String, Vec<Value>) {
    let (aliases, _) = tool_alias_map(messages);
    let mut systems = Vec::new();
    let mut input = Vec::new();
    for (i, msg) in messages.iter().enumerate() {
        match msg.role.as_str() {
            "system" => systems.push(msg.content.as_str()),
            "tool" => {
                input.push(json!({"type":"function_call_output","call_id":msg.tool_call_id.as_deref().unwrap_or(""),
                    "output":tagged_tool_content(msg, &aliases)}));
                vision::responses_images(messages, i, &mut input);
            }
            "assistant" => responses_assistant_items(msg, &mut input),
            _ => input.push(responses_user_item(msg)),
        }
    }
    (systems.join("\n\n"), input)
}

/// 依次追加助手正文和工具调用。
fn responses_assistant_items(msg: &ChatMessage, input: &mut Vec<Value>) {
    if !msg.content.is_empty() { input.push(json!({"role":"assistant","content":msg.content})); }
    for call in &msg.tool_calls {
        input.push(json!({"type":"function_call","call_id":call.id,"name":call.function.name,
            "arguments":wire_tool_arguments(&call.function.arguments)}));
    }
}

/// 编码 Responses 用户文本和图像。
fn responses_user_item(msg: &ChatMessage) -> Value {
    if msg.media.is_empty() {
        return json!({ "role": "user", "content": msg.content });
    }
    let mut parts = Vec::new();
    if !msg.content.is_empty() {
        parts.push(json!({ "type": "input_text", "text": msg.content }));
    }
    parts.extend(vision::media_blocks(&msg.media, "input_text", vision::tool_image_labels(msg), |m| {
        json!({ "type": "input_image", "image_url": format!("data:{};base64,{}", m.mime, m.data_base64) })
    }));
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

/// 将 Anthropic 工具回执及图片并入用户块。
fn build_anthropic_messages(messages: &[ChatMessage]) -> (String, Vec<Value>) {
    let (aliases, _) = tool_alias_map(messages);
    let mut systems = Vec::new();
    let mut grouped: Vec<(String, Vec<Value>)> = Vec::new();
    for msg in messages {
        match msg.role.as_str() {
            "system" => systems.push(msg.content.as_str()),
            "tool" => push_role_blocks(&mut grouped, "user", vec![vision::anthropic_tool(msg, tagged_tool_content(msg, &aliases))]),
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
        let parsed = parse_tool_arguments(&call.function.arguments).unwrap_or_else(|_| rejected_arguments());
        blocks.push(json!({ "type": "tool_use", "id": call.id, "name": call.function.name, "input": parsed }));
    }
    blocks
}

/// 组装 Anthropic 用户文本与视觉块。
fn anthropic_user_blocks(msg: &ChatMessage) -> Vec<Value> {
    let mut blocks = Vec::new();
    if !msg.content.is_empty() {
        blocks.push(json!({ "type": "text", "text": msg.content }));
    }
    blocks.extend(msg.media.iter().map(vision::anthropic_image));
    blocks
}

/// 保留分页 JSON，并给工具结果附证据编号。
fn tagged_tool_content(msg: &ChatMessage, aliases: &HashMap<String, String>) -> String {
    if msg.role != "tool" { return msg.content.clone(); }
    let alias = msg.tool_call_id.as_ref().and_then(|cid| aliases.get(cid));
    if let Some(content) = vision::structured_receipt(msg, alias.map(String::as_str)) { return content; }
    if let Some(alias) = alias && !msg.content.starts_with(&format!("[{alias}]")) {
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
