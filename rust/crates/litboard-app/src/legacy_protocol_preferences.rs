//! 根据旧服务商的显式配置和活动模型迁移协议。

use litboard_net::parse_url;

/// 按旧端点与模型判定可用协议。
pub(super) fn map_dialect(dialect: &str, base: &str, model: &str) -> String {
    match dialect.trim().to_ascii_lowercase().as_str() {
        "responses" => "openai_responses",
        "messages" => "anthropic",
        "chat" => "openai_chat",
        _ => infer_dialect(base, model),
    }.into()
}

/// 识别已知路径尾段及官方主机。
fn infer_dialect(base: &str, model: &str) -> &'static str {
    let Ok(url) = parse_url(base.trim()) else { return "openai_chat"; };
    let path = url.path_lower();
    let path = path.trim_end_matches('/');
    if path.ends_with("/messages") || path.ends_with("/anthropic") { return "anthropic"; }
    if path.ends_with("/responses") { return "openai_responses"; }
    if url.host == "anthropic.com" || url.host.ends_with(".anthropic.com") { return "anthropic"; }
    if url.host == "opencode.ai" || url.host.ends_with(".opencode.ai") {
        let model = model.trim().rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        if ["grok", "gpt-5", "gpt5", "muse"].iter().any(|prefix| model.starts_with(prefix)) {
            return "openai_responses";
        }
        if ["minimax", "qwen", "qwq"].iter().any(|prefix| model.starts_with(prefix)) {
            return "anthropic";
        }
    }
    "openai_chat"
}
