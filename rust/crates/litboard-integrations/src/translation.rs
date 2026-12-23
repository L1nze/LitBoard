//! 划词翻译适配：真实多服务商请求构造、文本分块与 200 条 LRU 结果缓存。

#[path = "translation_providers.rs"]
pub mod providers;

use crate::{HttpTransport, IntegrationError};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

pub use providers::{cnki_encrypt_words, google_tk};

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
    /// 单次最大字符限制与分块大小（严格对齐 Electron `js/translate.js` FREE_SERVICES）。
    pub const fn limits(self) -> (usize, usize) {
        match self {
            Self::Google => (10000, 1400),
            Self::Tencent => (10000, 2000),
            Self::Volc => (10000, 4000),
            Self::Cnki => (4000, 750),
            Self::MyMemory => (4000, 450),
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

/// 整理 PDF 划词文本为自然整句段落：合并单行软折行、修复英文断词连字符、保留空行分段。
pub fn normalize_text_for_translation(raw: &str) -> String {
    let unified = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut paragraphs: Vec<String> = Vec::new();
    let mut cur_lines: Vec<&str> = Vec::new();
    for line in unified.split('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !cur_lines.is_empty() {
                paragraphs.push(join_pdf_paragraph_lines(&cur_lines));
                cur_lines.clear();
            }
        } else {
            cur_lines.push(trimmed);
        }
    }
    if !cur_lines.is_empty() {
        paragraphs.push(join_pdf_paragraph_lines(&cur_lines));
    }
    paragraphs.join("\n\n")
}

/// 将同一自然段内的视觉折行拼接为流畅整句（自动去英文断行连字符、中文直连、英文补空格）。
fn join_pdf_paragraph_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    for line in lines {
        let clean: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if clean.is_empty() { continue; }
        if out.is_empty() { out.push_str(&clean); continue; }
        let next_first = clean.chars().next();
        let hyphen_break = out.ends_with('-')
            && out.chars().rev().nth(1).is_some_and(|c| c.is_ascii_alphabetic())
            && next_first.is_some_and(|c| c.is_ascii_lowercase());
        if hyphen_break || out.ends_with('\u{00ad}') {
            out.pop();
        } else if !is_cjk_join(out.chars().last(), next_first) {
            out.push(' ');
        }
        out.push_str(&clean);
    }
    out
}

/// 判断跨行边界两侧是否均为中日韩表意字符或全角标点（无需插入空格）。
fn is_cjk_join(prev: Option<char>, next: Option<char>) -> bool {
    let is_cjk = |c: char| matches!(c as u32, 0x3000..=0x303F | 0x3040..=0x30FF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF);
    prev.is_some_and(is_cjk) && next.is_some_and(is_cjk)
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

    /// 按服务端点和模型隔离翻译缓存。
    pub fn translate<T: HttpTransport>(
        &mut self,
        transport: &mut T,
        req: &TranslationRequest,
    ) -> Result<TranslationResult, IntegrationError> {
        let normalized = normalize_text_for_translation(&req.text);
        if normalized.is_empty() {
            return Err(IntegrationError::InvalidInput("请选择需要翻译的文字".into()));
        }
        let key = format!("{:?}", (req.provider, req.target, &req.endpoint, &req.model, &normalized));
        if let Some(cached) = self.cache_get(&key) {
            return Ok(TranslationResult {
                provider: req.provider,
                translation: cached,
                from_cache: true,
            });
        }
        let translated = self.request_remote(transport, req, &normalized)?;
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
            out.push(providers::translate_chunk_via_provider(transport, req, &chunk)?);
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

#[path = "translation_fallback.rs"]
mod fallback;
pub use fallback::with_fallback;

#[cfg(test)]
mod normalize_tests {
    use super::normalize_text_for_translation;

    #[test]
    fn joins_pdf_soft_line_breaks_dehyphenates_and_preserves_paragraphs() {
        let raw = "The medium supports two\ndifferent types of un-\nbounded sound waves.\n\n基于深度学习\n的载荷识别方法。";
        let norm = normalize_text_for_translation(raw);
        assert_eq!(
            norm,
            "The medium supports two different types of unbounded sound waves.\n\n基于深度学习的载荷识别方法。"
        );
    }
}
