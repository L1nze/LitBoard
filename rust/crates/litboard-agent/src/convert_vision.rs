//! 各模型协议的图片块与同批工具消息顺序。

use super::{chat_msg_json, responses_user_item};
use crate::messages::{ChatMessage, MessageMedia};
use serde_json::{Value, json};
use std::collections::HashMap;

/// 在同批工具结果后附加图像，维持调用顺序。
pub(super) fn chat_messages(messages: &[ChatMessage], replay: bool, aliases: &HashMap<String, String>) -> Vec<Value> {
    let mut out = Vec::new();
    for (i, msg) in messages.iter().enumerate() {
        out.push(chat_msg_json(msg, replay, aliases));
        if let Some(batch) = completed_tool_batch(messages, i) {
            out.extend(batch.iter().filter_map(tool_image_message).map(|image| chat_msg_json(&image, replay, aliases)));
        }
    }
    out
}

/// 返回当前位置刚完成的一组连续结果。
pub(super) fn completed_tool_batch(messages: &[ChatMessage], i: usize) -> Option<&[ChatMessage]> {
    if messages[i].role != "tool" || messages.get(i + 1).is_some_and(|next| next.role == "tool") { return None; }
    let start = messages[..i].iter().rposition(|m| m.role != "tool").map_or(0, |n| n + 1);
    Some(&messages[start..=i])
}

/// 将工具图片映射成仅在请求中出现的用户消息。
fn tool_image_message(tool: &ChatMessage) -> Option<ChatMessage> {
    if tool.media.is_empty() { return None; }
    Some(ChatMessage { role: "user".into(), content: format!("工具调用 {} 的图像：", tool.tool_call_id.as_deref().unwrap_or("")),
        media: tool.media.clone(), ..Default::default() })
}

/// 把已完成批次的视觉输入追加到 Responses 项。
pub(super) fn responses_images(messages: &[ChatMessage], i: usize, input: &mut Vec<Value>) {
    if let Some(batch) = completed_tool_batch(messages, i) {
        input.extend(batch.iter().filter_map(tool_image_message).map(|image| responses_user_item(&image)));
    }
}

/// 每张图片以相邻文字标明真实来源。
pub(super) fn media_blocks<'a>(media: &'a [MessageMedia], text_kind: &'a str, labelled: bool,
    encode: impl Fn(&MessageMedia) -> Value + 'a) -> impl Iterator<Item = Value> + 'a {
    media.iter().flat_map(move |image| {
        let label = (labelled && !image.label.is_empty()).then(|| json!({"type":text_kind,"text":image.label}));
        label.into_iter().chain(std::iter::once(encode(image)))
    })
}

/// 将带图工具回执编码成 Anthropic 原生结果块。
pub(super) fn anthropic_tool(msg: &ChatMessage, receipt: String) -> Value {
    let content = if msg.media.is_empty() { json!(receipt) } else {
        let mut blocks = vec![json!({"type":"text","text":receipt})];
        blocks.extend(media_blocks(&msg.media, "text", true, anthropic_image));
        json!(blocks)
    };
    json!({"type":"tool_result","tool_use_id":msg.tool_call_id.as_deref().unwrap_or(""),"content":content})
}

/// 构造 Anthropic 视觉源。
pub(super) fn anthropic_image(media: &MessageMedia) -> Value {
    json!({"type":"image","source":{"type":"base64","media_type":media.mime,"data":media.data_base64}})
}

/// 对分页附件回执保留 JSON 并剥离旧图片内联字段。
pub(super) fn structured_receipt(msg: &ChatMessage, alias: Option<&str>) -> Option<String> {
    let name = msg.name.as_deref()?;
    if !matches!(name, "list_session_files" | "read_session_file" | "search_session_file" | "render_pdf_pages" | "render_session_pdf_pages") {
        return None;
    }
    let mut value = serde_json::from_str::<Value>(&msg.content)
        .unwrap_or_else(|_| json!({"ok":false,"error":"旧工具回执不可用，请重新读取需要的范围"}));
    if let Some(obj) = value.as_object_mut() {
        if let Some(alias) = alias { obj.insert("evidenceId".into(), json!(alias)); }
        if let Some(images) = obj.get_mut("images").and_then(Value::as_array_mut) {
            for image in images.iter_mut().filter_map(Value::as_object_mut) {
                image.remove("base64");
                image.remove("dataUrl");
            }
        }
    }
    Some(value.to_string())
}

/// 判定工具生成的图像消息是否需要逐图标注。
pub(super) fn tool_image_labels(msg: &ChatMessage) -> bool {
    msg.media.iter().any(|media| media.label.starts_with("工具图像，"))
}
