//! 模型协议路由：Chat / Responses / Anthropic Messages 自动判别、端点拼装与请求头构造。

use litboard_net::parse_url;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Anthropic Messages 默认协议版本号。
pub const ANTHROPIC_VERSION: &str = "2023-06-01";
/// Anthropic Messages 必填 `max_tokens` 的内部兜底值。
pub const DEFAULT_MAX_TOKENS: u32 = 8192;

/// 支持的三种模型接口协议形态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiDialect {
    /// OpenAI Chat Completions（`POST {base}/chat/completions`）。
    Chat,
    /// OpenAI Responses API（`POST {base}/responses`）。
    Responses,
    /// Anthropic Messages API（`POST {base}/v1/messages`）。
    Messages,
}

impl ApiDialect {
    /// 从字符串解析协议形态，空值或 `auto` 返回 `None`。
    pub fn parse_override(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "chat" => Some(Self::Chat),
            "responses" => Some(Self::Responses),
            "messages" | "anthropic" => Some(Self::Messages),
            _ => None,
        }
    }
}

/// 构造请求头所需的上下文参数。
#[derive(Debug, Clone)]
pub struct HeaderInput<'a> {
    /// 协议形态。
    pub dialect: ApiDialect,
    /// 服务商 API Key。
    pub api_key: &'a str,
    /// 端点基础 URL。
    pub base_url: &'a str,
    /// 稳定会话标识（供 OpenCode `x-opencode-session` 路由）。
    pub session_id: &'a str,
    /// 客户端 User-Agent。
    pub user_agent: &'a str,
}

/// 判断给定 URL 是否指向 OpenCode Zen / Go 网关。
pub fn is_opencode_host(base_url: &str) -> bool {
    let Some(parsed) = parse_url(base_url).ok() else { return false };
    parsed.host == "opencode.ai" || parsed.host.ends_with(".opencode.ai")
}

/// 返回已知服务商展示名；未知主机返回去 `www.` 后的真实主机名。
pub fn provider_label(base_url: &str) -> String {
    let Ok(parsed) = parse_url(base_url) else { return String::new() };
    let host = parsed.host.as_str();
    if host == "opencode.ai" || host.ends_with(".opencode.ai") {
        let path = parsed.path_lower();
        return if path.contains("/zen/go") { "OpenCode Go" } else { "OpenCode Zen" }.to_string();
    }
    match host {
        "api.openai.com" => "OpenAI",
        "api.anthropic.com" => "Anthropic",
        "api.deepseek.com" => "DeepSeek",
        "api.moonshot.cn" => "Kimi",
        "api.kimi.com" | "api.kimi.ai" => "Kimi Code",
        "open.bigmodel.cn" => "智谱 GLM",
        "api.z.ai" => "Z.ai",
        "dashscope.aliyuncs.com" => "DashScope",
        "openrouter.ai" => "OpenRouter",
        "api.siliconflow.cn" => "SiliconFlow",
        other => other.strip_prefix("www.").unwrap_or(other),
    }
    .to_string()
}

/// 提取 `vendor/model` 中的模型短名（小写）。
pub fn model_tail(model: &str) -> String {
    let lower = model.trim().to_ascii_lowercase();
    lower.rsplit_once('/').map(|(_, tail)| tail).unwrap_or(&lower).to_string()
}

/// 根据已知模型系列判定是否可发送图片。
pub fn supports_vision(model: &str) -> bool {
    let model = model_tail(model);
    if ["-realtime", "-audio", "-transcribe", "-tts", "-embedding", "-search", "-image", "-computer-use"]
        .iter().any(|part| model.contains(part)) { return false; }
    let families = ["gpt-4o", "gpt-4.1", "gpt-4-turbo", "gpt-5", "gpt5", "gpt-6", "o4-mini",
        "claude-3", "claude-sonnet-4", "claude-opus-4", "claude-haiku-4", "gemini-2", "gemini-3",
        "kimi-k2.5", "kimi-k2.6", "glm-4v", "glm-4.5v", "glm-4.6v"];
    families.iter().any(|prefix| model.starts_with(prefix))
        || (model == "o1" || model.starts_with("o1-20") || model.starts_with("o1-pro"))
        || (model == "o3" || model.starts_with("o3-20") || model.starts_with("o3-pro"))
        || model.split(['-', '_', '.']).any(|tag| matches!(tag, "vision" | "vl" | "omni" | "qvq"))
}

/// 按显式指定 -> URL 尾段 -> Anthropic 官方域名 -> OpenCode 模型系列 -> Chat 顺序判定协议形态。
pub fn detect_dialect(base_url: &str, explicit: Option<ApiDialect>, model: &str) -> ApiDialect {
    if let Some(d) = explicit {
        return d;
    }
    if let Ok(parsed) = parse_url(base_url) {
        let path = parsed.path_lower();
        if path.ends_with("/messages") || path.ends_with("/anthropic") {
            return ApiDialect::Messages;
        }
        if path.ends_with("/responses") {
            return ApiDialect::Responses;
        }
        if parsed.host == "anthropic.com" || parsed.host.ends_with(".anthropic.com") {
            return ApiDialect::Messages;
        }
        if is_opencode_host(base_url)
            && let Some(by_model) = dialect_for_opencode_model(model)
        {
            return by_model;
        }
    }
    ApiDialect::Chat
}

/// OpenCode 网关按模型家族自动分流到 Responses 或 Messages。
fn dialect_for_opencode_model(model: &str) -> Option<ApiDialect> {
    let tail = model_tail(model);
    if tail.starts_with("grok") || tail.starts_with("gpt-5") || tail.starts_with("gpt5") || tail.starts_with("muse") {
        return Some(ApiDialect::Responses);
    }
    if tail.starts_with("minimax") || tail.starts_with("qwen") || tail.starts_with("qwq") {
        return Some(ApiDialect::Messages);
    }
    None
}

/// 拼装对话请求端点：若 `base_url` 已含对应协议尾段则原样保留。
pub fn endpoint_for(base_url: &str, dialect: ApiDialect) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let path = parse_url(base).map(|u| u.path_lower()).unwrap_or_default();
    match dialect {
        ApiDialect::Messages => {
            if path.ends_with("/messages") {
                base.to_string()
            } else if path.ends_with("/v1") {
                format!("{base}/messages")
            } else {
                format!("{base}/v1/messages")
            }
        }
        ApiDialect::Responses => {
            if path.ends_with("/responses") {
                base.to_string()
            } else if path.ends_with("/v1") {
                format!("{base}/responses")
            } else {
                format!("{base}/v1/responses")
            }
        }
        ApiDialect::Chat => {
            if path.ends_with("/chat/completions") {
                base.to_string()
            } else {
                format!("{base}/chat/completions")
            }
        }
    }
}

/// 拼装模型列表端点 `{prefix}/models`。
pub fn models_endpoint_for(base_url: &str, dialect: ApiDialect) -> String {
    let base = base_url.trim().trim_end_matches('/');
    for suffix in ["/chat/completions", "/responses", "/messages"] {
        if let Some(prefix) = strip_suffix_ci(base, suffix) {
            return format!("{prefix}/models");
        }
    }
    let path = parse_url(base).map(|u| u.path_lower()).unwrap_or_default();
    if dialect != ApiDialect::Chat && !path.ends_with("/v1") {
        format!("{base}/v1/models")
    } else {
        format!("{base}/models")
    }
}

/// 按协议形态生成鉴权与路由请求头（OpenCode 自动注入 `x-opencode-session`）。
pub fn build_headers(input: &HeaderInput<'_>) -> HashMap<String, String> {
    let mut headers = HashMap::new();
    headers.insert("Content-Type".to_string(), "application/json".to_string());
    match input.dialect {
        ApiDialect::Messages => {
            headers.insert("x-api-key".to_string(), input.api_key.to_string());
            headers.insert("anthropic-version".to_string(), ANTHROPIC_VERSION.to_string());
        }
        ApiDialect::Chat | ApiDialect::Responses => {
            headers.insert("Authorization".to_string(), format!("Bearer {}", input.api_key));
        }
    }
    let ua = input.user_agent.trim();
    if !ua.is_empty() {
        headers.insert("User-Agent".to_string(), ua.to_string());
    }
    if is_opencode_host(input.base_url) {
        let sid = input.session_id.trim();
        headers.insert(
            "x-opencode-session".to_string(),
            if sid.is_empty() { "litboard".to_string() } else { sid.to_string() },
        );
    }
    headers
}

/// 大小写无关后缀剥离辅助函数（校验 UTF-8 字符边界防 panic）。
fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() < suffix.len() {
        return None;
    }
    let split = s.len() - suffix.len();
    if !s.is_char_boundary(split) {
        return None;
    }
    if s[split..].eq_ignore_ascii_case(suffix) { Some(&s[..split]) } else { None }
}
