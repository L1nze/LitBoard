//! 阅读器多模态 VLM 框选识公式/识图与设置中心打通翻译服务（支持 OpenAI/Anthropic 与多翻译商）。

use crate::app_settings::{AiProviderConfig, AppSettings};
use crate::cred_vault::{cred_ai_provider_key, cred_translator_key};
use crate::reader_services::render_doc_raw_bitmap;
use crate::tools_bridge::LoadedReaderDoc;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use litboard_integrations::{
    HttpRequest, HttpResponse, HttpTransport, IntegrationError, TargetLang, TranslationProvider,
    TranslationRequest, TranslationService,
};
use litboard_platform::CredentialStore;
use litboard_reader_pdf::encode_rgba_to_png;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const FORMULA_PROMPT: &str = "请精确识别这张学术论文截图中的数学公式、表格或图表。数学公式必须使用规范 LaTeX（行间用 $$...$$，行内用 $...$），表格使用 Markdown 表格，仅输出干净的 Markdown + LaTeX 结果。";

/// 返回设置中心翻译服务商的可读中文显示名。
pub fn translator_provider_label(provider: &str) -> String {
    match provider.trim().to_ascii_lowercase().as_str() {
        "volc" => "火山翻译".into(),
        "tencent" => "腾讯翻译".into(),
        "google" => "Google 翻译".into(),
        "cnki" => "CNKI 学术".into(),
        "mymemory" => "MyMemory".into(),
        "aliyun" => "阿里云翻译".into(),
        "openai" => "OpenAI 翻译".into(),
        "deepseek" => "DeepSeek 翻译".into(),
        "qwen" => "通义千问翻译".into(),
        other if !other.is_empty() => other.to_owned(),
        _ => "火山翻译".into(),
    }
}

/// 按设置中心翻译服务商、目标语种与加密凭据执行划词翻译（复用 `TranslationService` LRU 缓存）。
pub fn translate_with_settings(
    settings: &AppSettings, creds: &dyn CredentialStore, text: &str, target_lang: &str, override_key: &str,
) -> Result<(String, String), String> {
    let clean = text.trim();
    if clean.is_empty() { return Err("待翻译文本为空".into()); }
    let raw_provider = settings.translator_provider.trim().to_ascii_lowercase();
    let label = translator_provider_label(&raw_provider);
    let target = if target_lang.starts_with("en") { TargetLang::En } else { TargetLang::Zh };
    let (provider, endpoint, model, api_key) = resolve_translator_config(settings, creds, &raw_provider, override_key);
    let req = TranslationRequest { provider, target, text: clean.to_owned(), endpoint, model, api_key };
    let mut transport = UreqIntegrationsTransport::new();
    let mut guard = shared_translation_service().lock().unwrap_or_else(|e| e.into_inner());
    let res = guard.translate(&mut transport, &req).map_err(|e| format!("{label}失败：{e}"))?;
    let note = if res.from_cache { format!("{label}（缓存命中）") } else { format!("{label}完成") };
    Ok((res.translation, note))
}

/// 将 PDF 指定页的归一化选区（万分比 `0..=10000`）以 2.0× 高清光栅裁剪并编码为 PNG。
pub fn crop_pdf_region_to_png(doc: &LoadedReaderDoc, page_index: usize, norm_bp: [u16; 4]) -> Result<(Vec<u8>, u32, u32), String> {
    let bmp = render_doc_raw_bitmap(doc, page_index, 200).map_err(|e| format!("渲染高清页面失败：{e}"))?;
    let (w, h) = (bmp.width.max(1), bmp.height.max(1));
    let x0 = ((u64::from(norm_bp[0].min(norm_bp[2])) * u64::from(w)) / 10_000) as u32;
    let y0 = ((u64::from(norm_bp[1].min(norm_bp[3])) * u64::from(h)) / 10_000) as u32;
    let x1 = (((u64::from(norm_bp[0].max(norm_bp[2])) * u64::from(w)) / 10_000) as u32).clamp(x0 + 1, w);
    let y1 = (((u64::from(norm_bp[1].max(norm_bp[3])) * u64::from(h)) / 10_000) as u32).clamp(y0 + 1, h);
    let (cw, ch) = ((x1 - x0).max(1), (y1 - y0).max(1));
    let mut cropped = Vec::with_capacity((cw as usize) * (ch as usize) * 4);
    for row in y0..y1 {
        let start = ((row as usize) * (w as usize) + (x0 as usize)) * 4;
        cropped.extend_from_slice(&bmp.rgba[start..start + (cw as usize) * 4]);
    }
    let sub = litboard_reader_core::PageBitmap::new(cw, ch, cropped, 1.0, 0).map_err(|e| format!("裁剪位图构造失败：{e}"))?;
    Ok((encode_rgba_to_png(&sub).map_err(|e| format!("PNG 编码失败：{e}"))?, cw, ch))
}

/// 将裁剪得到的 PNG 图像发送至设置中心已配置的多模态视觉模型（兼容 OpenAI 与 Anthropic 协议）。
pub fn recognize_formula_vlm(
    png_bytes: &[u8],
    settings: &AppSettings,
    creds: &dyn CredentialStore,
) -> Result<(String, String), String> {
    let prov = active_ai_provider(settings);
    let api_key = creds
        .get(&cred_ai_provider_key(&prov.id))
        .ok()
        .flatten()
        .unwrap_or_default();
    if api_key.trim().is_empty() {
        return Err(format!("请先在「设置中心 → AI 助手」为 {} 配置 API Key", prov.name));
    }
    let model = resolve_active_model(settings, &prov);
    let b64 = B64.encode(png_bytes);
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).build();
    let content = if prov.protocol.eq_ignore_ascii_case("anthropic") {
        call_anthropic_vision(&agent, &prov.base_url, &api_key, &model, &b64)?
    } else {
        call_openai_vision(&agent, &prov.base_url, &api_key, &model, &b64)?
    };
    Ok((content, format!("{} · {}", prov.name, model)))
}

/// 调用 OpenAI 兼容多模态视觉补全接口（`data:image/png;base64,...`）。
fn call_openai_vision(
    agent: &ureq::Agent,
    base_url: &str,
    api_key: &str,
    model: &str,
    b64_png: &str,
) -> Result<String, String> {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let payload = json!({
        "model": model,
        "temperature": 0.1,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": FORMULA_PROMPT},
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{b64_png}")}}
            ]
        }]
    });
    let resp = agent
        .post(&url)
        .set("Authorization", &format!("Bearer {}", api_key.trim()))
        .send_json(payload)
        .map_err(|e| format!("视觉模型请求失败：{e}"))?;
    let body: Value = resp.into_json().map_err(|e| format!("视觉响应解析失败：{e}"))?;
    body.pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "视觉模型未返回识别内容".into())
}

/// 调用 Anthropic Messages 多模态视觉接口识别公式与图表。
fn call_anthropic_vision(
    agent: &ureq::Agent,
    base_url: &str,
    api_key: &str,
    model: &str,
    b64_png: &str,
) -> Result<String, String> {
    let base = base_url.trim_end_matches('/');
    let url = if base.ends_with("/messages") { base.to_owned() } else { format!("{base}/messages") };
    let payload = json!({
        "model": model,
        "max_tokens": 2048,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": b64_png}},
                {"type": "text", "text": FORMULA_PROMPT}
            ]
        }]
    });
    let resp = agent
        .post(&url)
        .set("x-api-key", api_key.trim())
        .set("anthropic-version", "2023-06-01")
        .send_json(payload)
        .map_err(|e| format!("Anthropic 视觉请求失败：{e}"))?;
    let body: Value = resp.into_json().map_err(|e| format!("Anthropic 视觉响应解析失败：{e}"))?;
    body.pointer("/content/0/text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "Anthropic 视觉接口未返回文本内容".into())
}

/// 解析设置中心与加密凭据库中的翻译提供商、端点、模型及密钥。
fn resolve_translator_config(
    settings: &AppSettings,
    creds: &dyn CredentialStore,
    raw_provider: &str,
    override_key: &str,
) -> (TranslationProvider, String, String, String) {
    let provider = match raw_provider {
        "google" => TranslationProvider::Google,
        "tencent" => TranslationProvider::Tencent,
        "cnki" => TranslationProvider::Cnki,
        "mymemory" => TranslationProvider::MyMemory,
        "aliyun" => TranslationProvider::Aliyun,
        "openai" | "deepseek" | "qwen" | "llm" => TranslationProvider::OpenAiCompatible,
        _ => TranslationProvider::Volc,
    };
    let stored = creds.get(&cred_translator_key(raw_provider)).ok().flatten().unwrap_or_default();
    let ai_prov = settings.providers.iter().find(|p| p.id.eq_ignore_ascii_case(raw_provider))
        .cloned()
        .unwrap_or_else(|| active_ai_provider(settings));
    let ai_key = creds.get(&cred_ai_provider_key(&ai_prov.id)).ok().flatten().unwrap_or_default();
    let api_key = if !override_key.trim().is_empty() {
        override_key.trim().to_owned()
    } else if !stored.trim().is_empty() {
        stored
    } else if provider == TranslationProvider::OpenAiCompatible {
        ai_key
    } else {
        String::new()
    };
    let endpoint = if provider == TranslationProvider::OpenAiCompatible {
        format!("{}/chat/completions", ai_prov.base_url.trim_end_matches('/'))
    } else {
        String::new()
    };
    let model = if !settings.translator_model.trim().is_empty() {
        settings.translator_model.clone()
    } else {
        resolve_active_model(settings, &ai_prov)
    };
    (provider, endpoint, model, api_key)
}

/// 返回设置中心当前激活的 AI 服务商配置。
fn active_ai_provider(settings: &AppSettings) -> AiProviderConfig {
    settings.providers.iter().find(|p| p.id == settings.active_provider_id)
        .or_else(|| settings.providers.first()).cloned().unwrap_or_default()
}

/// 返回当前生效的 AI/VLM 模型名称。
fn resolve_active_model(settings: &AppSettings, prov: &AiProviderConfig) -> String {
    if !settings.active_model.trim().is_empty() { settings.active_model.clone() }
    else { prov.models.first().cloned().unwrap_or_else(|| "gpt-4.1-mini".into()) }
}

/// 返回进程级共享翻译 LRU 缓存服务。
fn shared_translation_service() -> &'static Mutex<TranslationService> {
    static SVC: OnceLock<Mutex<TranslationService>> = OnceLock::new();
    SVC.get_or_init(|| Mutex::new(TranslationService::new()))
}

/// 桥接 `ureq` 到 `litboard_integrations::HttpTransport`（兼容免费 MyMemory 与付费 OpenAI 端点）。
struct UreqIntegrationsTransport {
    agent: ureq::Agent,
}

impl UreqIntegrationsTransport {
    /// 构造带 12 秒超时的翻译 HTTP 传输层。
    fn new() -> Self {
        Self { agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(12)).build() }
    }
}

impl HttpTransport for UreqIntegrationsTransport {
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, IntegrationError> {
        if request.url.starts_with("https://translate.litboard.local/") {
            return dispatch_free_mymemory(&self.agent, &request.body);
        }
        let mut req = self.agent.request(&request.method, &request.url);
        for (k, v) in &request.headers { req = req.set(k, v); }
        let resp = req.send_bytes(&request.body).map_err(|e| IntegrationError::Http(e.to_string()))?;
        let status = resp.status();
        let text = resp.into_string().map_err(|e| IntegrationError::Http(e.to_string()))?;
        Ok(HttpResponse { status, headers: BTreeMap::new(), body: text.into_bytes() })
    }
}

/// 将免费翻译路由按 ≤420 字符分块转发至 MyMemory API，规避 500 字符上限报错。
fn dispatch_free_mymemory(agent: &ureq::Agent, body: &[u8]) -> Result<HttpResponse, IntegrationError> {
    let val: Value = serde_json::from_slice(body).unwrap_or_default();
    let text = val.get("text").and_then(Value::as_str).unwrap_or("").trim();
    let pair = if val.get("target").and_then(Value::as_str).unwrap_or("zh").starts_with("en") { "zh-CN|en" } else { "en|zh-CN" };
    let mut parts = Vec::new();
    for chunk in split_translate_chunks(text, 420) {
        let resp = agent.get("https://api.mymemory.translated.net/get").query("q", &chunk).query("langpair", pair)
            .call().map_err(|e| IntegrationError::Http(e.to_string()))?;
        let raw: Value = resp.into_json().map_err(|e| IntegrationError::Http(e.to_string()))?;
        if let Some(t) = raw.pointer("/responseData/translatedText").and_then(Value::as_str) { parts.push(t.trim().to_owned()); }
    }
    let merged = json!({ "responseData": { "translatedText": parts.join("\n") } }).to_string();
    Ok(HttpResponse { status: 200, headers: BTreeMap::new(), body: merged.into_bytes() })
}

/// 按自然句边界或空白将长文本切分为不超过 `max_chars` 的片段。
fn split_translate_chunks(text: &str, max_chars: usize) -> Vec<String> {
    if text.chars().count() <= max_chars { return vec![text.to_owned()]; }
    let (mut chunks, mut cur) = (Vec::new(), String::new());
    for word in text.split_whitespace() {
        if !cur.is_empty() && cur.chars().count() + word.chars().count() + 1 > max_chars {
            chunks.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() { cur.push(' '); }
        cur.push_str(word);
    }
    if !cur.is_empty() { chunks.push(cur); }
    chunks
}
