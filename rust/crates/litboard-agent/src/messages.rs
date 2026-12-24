//! 统一对话消息、工具调用、用量统计与内部模型请求 DTO。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 函数调用详情。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolFunctionCall {
    /// 工具名称。
    pub name: String,
    /// JSON 编码的调用参数串。
    pub arguments: String,
}

/// 标准化的模型工具调用条目。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// 调用唯一标识。
    pub id: String,
    /// 调用类型（固定 `"function"`）。
    #[serde(rename = "type", default = "default_function_type")]
    pub kind: String,
    /// 函数名称与参数。
    pub function: ToolFunctionCall,
}

/// 默认函数调用类型。
fn default_function_type() -> String {
    "function".to_string()
}

/// 令牌消耗统计。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    /// 输入提示词 token 数。
    pub prompt_tokens: u64,
    /// 输出补全 token 数。
    pub completion_tokens: u64,
    /// 是否由本地字符数粗估得出。
    #[serde(default, skip_serializing_if = "is_false")]
    pub estimated: bool,
}

/// serde 跳过 false 标志。
fn is_false(v: &bool) -> bool {
    !*v
}

/// 随用户消息发送的多模态媒体块（如 Base64 编码的 PNG/JPEG/WebP 图片）。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageMedia {
    /// MIME 类型（如 `image/png`、`image/jpeg`）。
    pub mime: String,
    /// Base64 编码的原始字节串（不含 `data:` 前缀）。
    pub data_base64: String,
    /// 展示标签或文件名。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

/// 调试媒体时只显示类型和字节长度。
impl std::fmt::Debug for MessageMedia {
    /// 输出媒体类型与编码长度。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessageMedia").field("mime", &self.mime).field("encoded_len", &self.data_base64.len()).finish()
    }
}

/// 内部统一对话消息（兼容 `rust/fixtures/ai-session.json`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// 角色（`system` / `user` / `assistant` / `tool` / `error`）。
    pub role: String,
    /// 文本内容。
    #[serde(default)]
    pub content: String,
    /// 可选推理思考内容。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    /// 助手发出的工具调用列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// 工具返回对应的调用 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// 工具名称（`role == "tool"` 时使用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 所属轮次 ID。
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "turnId")]
    pub turn_id: Option<String>,
    /// 可选本条回复的用量。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    /// 可选多模态图片附件块（用于发往支持视觉的 LLM 接口）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<MessageMedia>,
}

impl ChatMessage {
    /// 复制检查点元数据，跳过请求中的媒体字节。
    pub(crate) fn transcript_copy(&self) -> Self {
        Self { role: self.role.clone(), content: self.content.clone(), reasoning: self.reasoning.clone(),
            tool_calls: self.tool_calls.clone(), tool_call_id: self.tool_call_id.clone(), name: self.name.clone(),
            turn_id: self.turn_id.clone(), usage: self.usage.clone(), media: Vec::new() }
    }
}

/// 下发给模型的工具 Schema 定义。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDefinition {
    /// 工具名称。
    pub name: String,
    /// 给模型阅读的用途说明。
    pub description: String,
    /// JSON Schema 参数定义对象。
    pub parameters: Value,
}

/// 统一内部模型请求结构。
#[derive(Debug, Clone, Default)]
pub struct ChatRequest {
    /// 模型标识。
    pub model: String,
    /// 对话历史消息。
    pub messages: Vec<ChatMessage>,
    /// 可用工具清单。
    pub tools: Vec<ToolDefinition>,
    /// 最大输出 token 数。
    pub max_tokens: Option<u32>,
    /// 推理强度（如 `low`/`medium`/`high`）。
    pub reasoning_effort: Option<String>,
    /// 是否启用流式响应。
    pub stream: bool,
    /// 是否在 Chat 请求中回放 `reasoning_content`（如 DeepSeek 推理模型要求）。
    pub replay_reasoning: bool,
}
