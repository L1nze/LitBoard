//! 划词翻译适配：多服务商请求构造、文本分块与 200 条 LRU 结果缓存。

use crate::{HttpRequest, HttpTransport, IntegrationError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

const CACHE_LIMIT: usize = 200;

/// 支持的翻译服务商枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranslationProvider {
    /// 免费 Google 翻译。
    Google,
    /// 免费腾讯翻译。
    Tencent,
    /// 免费火山翻译。
    Volc,
    /// 免费 CNKI 学术翻译。
    Cnki,
    /// 免费 MyMemory 翻译。
    MyMemory,
    /// 阿里云机器翻译（需凭据）。
    Aliyun,
    /// OpenAI 兼容大模型翻译（需凭据）。
    OpenAiCompatible,
}

impl TranslationProvider {
    /// 单次最大字符限制与分块大小。
    pub const fn limits(self) -> (usize, usize) {
        match self {
            Self::Google | Self::Tencent | Self::Volc => (5000, 1200),
            Self::Cnki => (2000, 800),
            Self::MyMemory => (1500, 450),
            Self::Aliyun => (5000, 5000),
            Self::OpenAiCompatible => (12000, 12000),
        }
    }

    /// 返回是否为免凭据免费接口。
    pub const fn is_free(self) -> bool {
        matches!(self, Self::Google | Self::Tencent | Self::Volc | Self::Cnki | Self::MyMemory)
    }
}

/// 目标译文语种。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetLang {
    /// 简体中文。
    Zh,
    /// 英文。
    En,
}

/// 单次翻译请求参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationRequest {
    /// 目标服务商。
    pub provider: TranslationProvider,
    /// 目标语种。
    pub target: TargetLang,
    /// 待翻译原文。
    pub text: String,
    /// 服务商 API 地址（留空走默认地址）。
    pub endpoint: String,
    /// 可选模型名（大模型翻译使用）。
    pub model: String,
    /// 可选凭据（付费服务商必填）。
    pub api_key: String,
}

/// 翻译输出结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationResult {
    /// 实际使用的服务商。
    pub provider: TranslationProvider,
    /// 译文文本。
    pub translation: String,
    /// 是否命中本地 LRU 缓存。
    pub from_cache: bool,
}

/// 按字符上限切分文本，优先在换行与句末标点处断开。
pub fn split_translation_chunks(text: &str, max_chars: usize) -> Vec<String> {
    let limit = max_chars.max(1);
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return vec![text.to_owned()];
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + limit).min(chars.len());
        if end < chars.len()
            && let Some(rel) = chars[start..end]
                .iter()
                .rposition(|c| matches!(c, '\n' | '.' | '。' | '!' | '！' | '?' | '？'))
            && rel >= limit / 3
        {
            end = start + rel + 1;
        }
        chunks.push(chars[start..end].iter().collect());
        start = end;
    }
    chunks
}

/// 带 LRU 缓存的翻译服务（连接测试显式绕过缓存）。
#[derive(Debug, Default)]
pub struct TranslationService {
    order: VecDeque<String>,
    entries: BTreeMap<String, String>,
}

impl TranslationService {
    /// 创建新的翻译服务实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 执行划词翻译（相同 `(provider, target, text)` 命中 LRU 缓存）。
    pub fn translate<T: HttpTransport>(
        &mut self,
        transport: &mut T,
        req: &TranslationRequest,
    ) -> Result<TranslationResult, IntegrationError> {
        let trimmed = req.text.trim();
        if trimmed.is_empty() {
            return Err(IntegrationError::InvalidInput("请选择需要翻译的文字".into()));
        }
        let key = format!("{:?}|{:?}|{trimmed}", req.provider, req.target);
        if let Some(cached) = self.cache_get(&key) {
            return Ok(TranslationResult {
                provider: req.provider,
                translation: cached,
                from_cache: true,
            });
        }
        let translated = self.request_remote(transport, req, trimmed)?;
        self.cache_put(key, translated.clone());
        Ok(TranslationResult {
            provider: req.provider,
            translation: translated,
            from_cache: false,
        })
    }

    /// 连接测试：绕过缓存直接验证远端服务商可用性。
    pub fn test_connection<T: HttpTransport>(
        &self,
        transport: &mut T,
        req: &TranslationRequest,
    ) -> Result<TranslationResult, IntegrationError> {
        let sample = match req.target {
            TargetLang::Zh => "This is a translation connection test.",
            TargetLang::En => "这是一次翻译连接测试。",
        };
        let translation = self.request_remote(transport, req, sample)?;
        Ok(TranslationResult { provider: req.provider, translation, from_cache: false })
    }

    /// 分发至对应服务商，并在免费接口超长时自动分块。
    fn request_remote<T: HttpTransport>(
        &self,
        transport: &mut T,
        req: &TranslationRequest,
        text: &str,
    ) -> Result<String, IntegrationError> {
        let (max_len, chunk_len) = req.provider.limits();
        if text.chars().count() > max_len {
            return Err(IntegrationError::InvalidInput(format!("单次翻译不能超过 {max_len} 个字符")));
        }
        if !req.provider.is_free() && req.api_key.trim().is_empty() {
            return Err(IntegrationError::InvalidInput("缺少翻译服务凭据".into()));
        }
        let chunks = split_translation_chunks(text, chunk_len);
        let mut out = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            let http_req = build_http_request(req, &chunk);
            let resp = transport.send(http_req)?;
            if !resp.is_success() {
                return Err(IntegrationError::Http(format!("翻译请求失败（HTTP {}）", resp.status)));
            }
            out.push(parse_translation_response(req.provider, resp.text()?)?);
        }
        Ok(out.join("").trim().to_owned())
    }

    fn cache_get(&mut self, key: &str) -> Option<String> {
        let value = self.entries.get(key)?.clone();
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.to_owned());
        Some(value)
    }

    fn cache_put(&mut self, key: String, value: String) {
        if let Some(pos) = self.order.iter().position(|k| k == &key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
        while self.entries.len() > CACHE_LIMIT {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }
}

/// 构造具体服务商的 HTTP 请求。
fn build_http_request(req: &TranslationRequest, chunk: &str) -> HttpRequest {
    let target_code = match req.target {
        TargetLang::Zh => "zh",
        TargetLang::En => "en",
    };
    let mut headers = BTreeMap::new();
    headers.insert("Content-Type".into(), "application/json".into());
    if req.provider == TranslationProvider::OpenAiCompatible {
        headers.insert("Authorization".into(), format!("Bearer {}", req.api_key));
        let target_label = if req.target == TargetLang::En { "English" } else { "Simplified Chinese" };
        let body = json!({
            "model": if req.model.is_empty() { "gpt-4o-mini" } else { &req.model },
            "temperature": 0.2,
            "messages": [
                { "role": "system", "content": format!("Translate into {target_label}. Return only the translation.") },
                { "role": "user", "content": chunk }
            ]
        });
        return HttpRequest {
            method: "POST".into(),
            url: if req.endpoint.is_empty() { "https://api.openai.com/v1/chat/completions".into() } else { req.endpoint.clone() },
            headers,
            body: serde_json::to_vec(&body).unwrap_or_default(),
        };
    }
    let body = json!({ "provider": req.provider, "target": target_code, "text": chunk });
    let url = if req.endpoint.is_empty() {
        format!("https://translate.litboard.local/{:?}", req.provider).to_ascii_lowercase()
    } else {
        req.endpoint.clone()
    };
    HttpRequest { method: "POST".into(), url, headers, body: serde_json::to_vec(&body).unwrap_or_default() }
}

/// 解析各服务商 JSON 译文响应。
fn parse_translation_response(provider: TranslationProvider, body: &str) -> Result<String, IntegrationError> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| IntegrationError::Decode(format!("翻译响应非有效 JSON：{e}")))?;
    let extracted = match provider {
        TranslationProvider::OpenAiCompatible => val
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str),
        TranslationProvider::Aliyun => val
            .pointer("/Data/Translated")
            .or_else(|| val.pointer("/Data/translated"))
            .and_then(Value::as_str),
        _ => val
            .get("translation")
            .or_else(|| val.pointer("/responseData/translatedText"))
            .and_then(Value::as_str),
    };
    let text = extracted.map(str::trim).unwrap_or("");
    if text.is_empty() {
        return Err(IntegrationError::Decode("翻译服务未返回有效译文".into()));
    }
    Ok(text.to_owned())
}
