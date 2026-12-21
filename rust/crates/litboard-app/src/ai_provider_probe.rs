//! 设置中心 AI 服务商真实网络操作：拉取模型列表（`GET /models`）与单次模型连通性测试。

use crate::app_settings::AppSettings;
use litboard_net::{CancelToken, UrlPolicy, validate_url};
use litboard_ui::AgentProviderPresetView;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// 从设置中心已配置的 `providers` 生成对话面板服务商/模型快捷清单及当前激活下标。
pub fn build_presets_from_settings(settings: &AppSettings) -> (Vec<AgentProviderPresetView>, usize) {
    let mut presets = Vec::new();
    let mut active_idx = 0usize;
    for p in &settings.providers {
        let name = if p.name.trim().is_empty() { p.id.as_str() } else { p.name.trim() };
        let is_local = validate_url(&p.base_url, UrlPolicy::HttpsOrLocalhost)
            .map(|u| litboard_net::url::is_localhost_name(&u.host))
            .unwrap_or(false);
        let models: Vec<String> = if p.models.is_empty() {
            vec![if settings.active_provider_id == p.id && !settings.active_model.trim().is_empty() { settings.active_model.clone() } else { "gpt-4o-mini".into() }]
        } else { p.models.clone() };
        for model in models {
            if p.id == settings.active_provider_id && model == settings.active_model {
                active_idx = presets.len();
            }
            presets.push(AgentProviderPresetView {
                label: format!("{name} · {model}"),
                provider_name: name.to_owned(),
                base_url: p.base_url.clone(),
                model,
                requires_key: !is_local,
            });
        }
    }
    (presets, active_idx)
}

/// 从指定服务商端点真实拉取可用模型 ID 列表（兼容 OpenAI `/models` 与 Ollama `/api/tags`）。
pub fn fetch_ai_models_real(
    base_url: &str,
    protocol: &str,
    api_key: &str,
    cancel: Option<CancelToken>,
) -> Result<Vec<String>, String> {
    if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
        return Err("已取消拉取模型".into());
    }
    let clean = base_url.trim().trim_end_matches('/');
    validate_url(clean, UrlPolicy::HttpsOrLocalhost).map_err(|e| format!("Base URL 无效：{e}"))?;
    let url = format!("{clean}/models");
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).build();
    let mut req = agent.get(&url).set("Accept", "application/json");
    req = apply_auth_headers(req, protocol, api_key);
    let resp = req.call().map_err(|e| format!("拉取模型失败：{e}"))?;
    let body: Value = resp.into_json().map_err(|e| format!("解析模型列表 JSON 失败：{e}"))?;
    let mut models = extract_model_ids(&body);
    models.sort();
    models.dedup();
    if models.is_empty() {
        return Err("接口返回成功但未解析到模型列表".into());
    }
    Ok(models)
}

/// 向指定服务商的当前模型发送极简探测请求，验证协议、端点、密钥与模型可用性。
pub fn test_ai_provider_real(
    base_url: &str,
    protocol: &str,
    model: &str,
    api_key: &str,
    cancel: Option<CancelToken>,
) -> Result<String, String> {
    if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
        return Err("已取消模型测试".into());
    }
    let clean = base_url.trim().trim_end_matches('/');
    validate_url(clean, UrlPolicy::HttpsOrLocalhost).map_err(|e| format!("Base URL 无效：{e}"))?;
    let mdl = model.trim();
    if mdl.is_empty() {
        return Err("请先选择或填写要测试的模型名".into());
    }
    let started = Instant::now();
    let (url, payload) = build_probe_request(clean, protocol, mdl);
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build();
    let mut req = agent.post(&url).set("Content-Type", "application/json");
    req = apply_auth_headers(req, protocol, api_key);
    let resp = req.send_json(payload).map_err(format_ureq_error)?;
    let body: Value = resp.into_json().map_err(|e| format!("模型响应解析失败：{e}"))?;
    let reply = extract_probe_reply(&body);
    let ms = started.elapsed().as_millis();
    Ok(format!("模型 [{mdl}] 测试通过（{ms}ms · {reply}）"))
}

/// 按协议类型附加鉴权请求头（Anthropic 走 `x-api-key`，OpenAI 走 `Bearer`）。
fn apply_auth_headers(req: ureq::Request, protocol: &str, api_key: &str) -> ureq::Request {
    let key = api_key.trim();
    if protocol.eq_ignore_ascii_case("anthropic") {
        let r = req.set("anthropic-version", "2023-06-01");
        if key.is_empty() { r } else { r.set("x-api-key", key) }
    } else if key.is_empty() {
        req
    } else {
        req.set("Authorization", &format!("Bearer {key}"))
    }
}

/// 按接口协议构造极简 1-token 连通性探测端点与 JSON 载荷。
fn build_probe_request(clean_base: &str, protocol: &str, model: &str) -> (String, Value) {
    if protocol.eq_ignore_ascii_case("anthropic") {
        let url = if clean_base.ends_with("/messages") { clean_base.to_owned() } else { format!("{clean_base}/messages") };
        (url, json!({ "model": model, "max_tokens": 16, "messages": [{ "role": "user", "content": "Reply with OK only." }] }))
    } else if protocol.eq_ignore_ascii_case("openai_responses") {
        let url = if clean_base.ends_with("/responses") { clean_base.to_owned() } else { format!("{clean_base}/responses") };
        (url, json!({ "model": model, "max_output_tokens": 16, "input": "Reply with OK only." }))
    } else {
        let url = if clean_base.ends_with("/chat/completions") { clean_base.to_owned() } else { format!("{clean_base}/chat/completions") };
        (url, json!({ "model": model, "max_tokens": 16, "messages": [{ "role": "user", "content": "Reply with OK only." }] }))
    }
}

/// 从 OpenAI `data[].id`、Anthropic `data[].id` 或 Ollama `models[].name` 提取模型名。
fn extract_model_ids(body: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["data", "models"] {
        if let Some(arr) = body.get(key).and_then(Value::as_array) {
            for item in arr {
                if let Some(id) = item.get("id").or_else(|| item.get("name")).and_then(Value::as_str) {
                    let s = id.trim();
                    if !s.is_empty() { out.push(s.to_owned()); }
                }
            }
        }
    }
    out
}

/// 从三协议响应体提取简短回复文本供测试结果展示。
fn extract_probe_reply(body: &Value) -> String {
    let raw = body.pointer("/choices/0/message/content")
        .or_else(|| body.pointer("/content/0/text"))
        .or_else(|| body.get("output_text"))
        .or_else(|| body.pointer("/output/0/content/0/text"))
        .and_then(Value::as_str)
        .unwrap_or("已响应");
    let clean: String = raw.trim().chars().take(24).collect();
    if clean.is_empty() { "已响应".into() } else { clean }
}

/// 格式化 `ureq::Error` 为简明中文错误原因（优先提取服务端 error.message）。
fn format_ureq_error(err: ureq::Error) -> String {
    match err {
        ureq::Error::Status(code, resp) => {
            let text = resp.into_string().unwrap_or_default();
            let detail = serde_json::from_str::<Value>(&text).ok()
                .and_then(|v| v.pointer("/error/message").or_else(|| v.get("message")).and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_else(|| text.chars().take(80).collect());
            if detail.trim().is_empty() { format!("HTTP {code}") } else { format!("HTTP {code}：{detail}") }
        }
        other => format!("网络请求失败：{other}"),
    }
}
