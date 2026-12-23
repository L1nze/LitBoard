//! 划词翻译真实服务商请求构造与响应解析（严格对齐 Electron `js/translate.js` 与 `electron/integrations/translation.js`）。

use crate::translation::{TargetLang, TranslationProvider, TranslationRequest};
use crate::{HttpRequest, HttpTransport, IntegrationError};
use aes::{Aes128, cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray}};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use hmac::{Hmac, KeyInit as _, Mac};
use serde_json::{Value, json};
use sha1::Sha1;
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TENCENT_CLIENT_KEY: &str = "browser-chrome-110.0.0-Mac OS-df4bd4c5-a65d-44b2-a40f-42f34f3535f2-1677486696487";
const CNKI_AES_KEY: &[u8; 16] = b"4e87183cfd3a45fe";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const CNKI_TOKEN_TTL: Duration = Duration::from_secs(240);

/// 发送翻译分片并解析服务响应。
pub(crate) fn translate_chunk_via_provider<T: HttpTransport>(
    transport: &mut T,
    req: &TranslationRequest,
    chunk: &str,
) -> Result<String, IntegrationError> {
    let mut http_req = match req.provider {
        TranslationProvider::Volc => build_volc_request(req, chunk),
        TranslationProvider::Tencent => build_tencent_request(req, chunk),
        TranslationProvider::Google => build_google_request(req, chunk),
        TranslationProvider::MyMemory => build_mymemory_request(req, chunk),
        TranslationProvider::Cnki => {
            let token = fetch_cnki_token(transport, &req.endpoint)?;
            build_cnki_request(req, &cnki_encrypt_words(chunk), &token)
        }
        TranslationProvider::Aliyun => build_aliyun_request(req, chunk)?,
        TranslationProvider::OpenAiCompatible => build_openai_request(req, chunk),
    };
    if req.provider.is_free() {
        http_req.headers.entry("User-Agent".into()).or_insert_with(|| BROWSER_UA.into());
        http_req.headers.insert("Accept".into(), "application/json, text/plain, */*".into());
    }
    let resp = transport.send(http_req)?;
    let body = resp.text().unwrap_or("");
    if !resp.is_success() {
        return Err(format_http_error(req.provider, resp.status, body));
    }
    parse_provider_response(req.provider, body)
}

/// 将非 2xx HTTP 状态码映射为可读中文错误（含 MyMemory/Google 429 限流提示）。
fn format_http_error(provider: TranslationProvider, status: u16, body: &str) -> IntegrationError {
    if provider == TranslationProvider::MyMemory && status == 429 {
        return IntegrationError::Http("MyMemory 免费额度已用完（匿名每日约 5000 字符），请切换火山/腾讯/CNKI 翻译".into());
    }
    if status == 429 {
        return IntegrationError::Http("翻译服务临时限流（HTTP 429），请稍后重试或切换其他服务商".into());
    }
    let detail = extract_error_detail(body);
    let suffix = if detail.is_empty() { String::new() } else { format!("：{detail}") };
    IntegrationError::Http(format!("翻译请求失败（HTTP {status}）{suffix}"))
}

/// 构造火山翻译真实扩展端点 POST 请求。
fn build_volc_request(req: &TranslationRequest, chunk: &str) -> HttpRequest {
    let target = if req.target == TargetLang::En { "en" } else { "zh" };
    let mut headers = BTreeMap::new();
    headers.insert("Content-Type".into(), "application/json".into());
    let body = json!({ "source_language": "auto", "target_language": target, "text": chunk });
    let url = if req.endpoint.is_empty() { "https://translate.volcengine.com/crx/translate/v1/".into() } else { req.endpoint.clone() };
    HttpRequest { method: "POST".into(), url, headers, body: serde_json::to_vec(&body).unwrap_or_default() }
}

/// 构造腾讯交互翻译真实 `transmart.qq.com/api/imt` 请求。
fn build_tencent_request(req: &TranslationRequest, chunk: &str) -> HttpRequest {
    let target = if req.target == TargetLang::En { "en" } else { "zh" };
    let mut headers = BTreeMap::new();
    headers.insert("Content-Type".into(), "application/json".into());
    headers.insert("Referer".into(), "https://transmart.qq.com/zh-CN/index".into());
    headers.insert("User-Agent".into(), "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/110.0.0.0 Safari/537.36".into());
    let body = json!({
        "header": { "fn": "auto_translation", "client_key": TENCENT_CLIENT_KEY },
        "type": "plain", "model_category": "normal",
        "source": { "lang": "auto", "text_list": [chunk] }, "target": { "lang": target }
    });
    let url = if req.endpoint.is_empty() { "https://transmart.qq.com/api/imt".into() } else { req.endpoint.clone() };
    HttpRequest { method: "POST".into(), url, headers, body: serde_json::to_vec(&body).unwrap_or_default() }
}

/// 构造 Google 免费翻译 `translate_a/single` 请求（含与 `js/translate.js` 一致的 `tk` 签名）。
fn build_google_request(req: &TranslationRequest, chunk: &str) -> HttpRequest {
    let target = if req.target == TargetLang::En { "en" } else { "zh-CN" };
    let base = if req.endpoint.is_empty() { "https://translate.googleapis.com/translate_a/single" } else { req.endpoint.as_str() };
    let url = format!("{base}?client=gtx&sl=auto&tl={}&dt=t&tk={}&q={}", rfc3986_encode(target), google_tk(chunk), rfc3986_encode(chunk));
    HttpRequest { method: "GET".into(), url, headers: BTreeMap::new(), body: Vec::new() }
}

/// 构造 MyMemory 翻译 GET 请求（`Autodetect|<target>`）。
fn build_mymemory_request(req: &TranslationRequest, chunk: &str) -> HttpRequest {
    let target = if req.target == TargetLang::En { "en" } else { "zh-CN" };
    let base = if req.endpoint.is_empty() { "https://api.mymemory.translated.net/get" } else { req.endpoint.as_str() };
    let url = format!("{base}?q={}&langpair=Autodetect%7C{}", rfc3986_encode(chunk), rfc3986_encode(target));
    HttpRequest { method: "GET".into(), url, headers: BTreeMap::new(), body: Vec::new() }
}

/// 获取并缓存 4 分钟 CNKI 学术翻译访问令牌（附带浏览器 Origin/Referer 规避 WAF 复位）。
fn fetch_cnki_token<T: HttpTransport>(transport: &mut T, endpoint_override: &str) -> Result<String, IntegrationError> {
    static CACHE: OnceLock<Mutex<Option<(String, Instant)>>> = OnceLock::new();
    let cell = CACHE.get_or_init(|| Mutex::new(None));
    if endpoint_override.is_empty() && let Ok(g) = cell.lock() && let Some((tok, ts)) = g.as_ref() && ts.elapsed() < CNKI_TOKEN_TTL {
        return Ok(tok.clone());
    }
    let url = if endpoint_override.is_empty() { "https://dict.cnki.net/fyzs-front-api/getToken".into() } else { format!("{}/getToken", endpoint_override.trim_end_matches('/')) };
    let resp = transport.send(HttpRequest { method: "GET".into(), url, headers: cnki_headers(None), body: Vec::new() })?;
    if !resp.is_success() { return Err(IntegrationError::Http(format!("获取 CNKI 翻译令牌失败（HTTP {}）", resp.status))); }
    let val: Value = serde_json::from_str(resp.text()?).map_err(|e| IntegrationError::Decode(format!("CNKI 令牌 JSON 无效：{e}")))?;
    let tok = (val.get("code").and_then(Value::as_i64) == Some(200)).then(|| val.get("data").and_then(Value::as_str)).flatten().unwrap_or("");
    if tok.is_empty() { return Err(IntegrationError::Decode("无法获取 CNKI 翻译令牌".into())); }
    if endpoint_override.is_empty() && let Ok(mut g) = cell.lock() { *g = Some((tok.to_owned(), Instant::now())); }
    Ok(tok.to_owned())
}

/// 构造 CNKI `literaltranslation` 加密正文请求。
fn build_cnki_request(req: &TranslationRequest, words: &str, token: &str) -> HttpRequest {
    let url = if req.endpoint.is_empty() { "https://dict.cnki.net/fyzs-front-api/translate/literaltranslation".into() } else { format!("{}/translate/literaltranslation", req.endpoint.trim_end_matches('/')) };
    let body = json!({ "words": words, "translateType": Value::Null });
    HttpRequest { method: "POST".into(), url, headers: cnki_headers(Some(token)), body: serde_json::to_vec(&body).unwrap_or_default() }
}

/// 构造知网令牌与正文请求头。
fn cnki_headers(token: Option<&str>) -> BTreeMap<String, String> {
    let mut h = BTreeMap::new();
    h.insert("Accept".into(), "application/json, text/plain, */*".into());
    h.insert("Origin".into(), "https://dict.cnki.net".into());
    h.insert("Referer".into(), "https://dict.cnki.net/".into());
    h.insert("User-Agent".into(), BROWSER_UA.into());
    if let Some(tok) = token {
        h.insert("Content-Type".into(), "application/json;charset=UTF-8".into());
        h.insert("Token".into(), tok.to_owned());
    }
    h
}

/// 按 Electron `cnkiWords` 契约用 AES-128-ECB + PKCS7 加密并转为 URL 安全 Base64。
pub fn cnki_encrypt_words(text: &str) -> String {
    let cipher = Aes128::new(GenericArray::from_slice(CNKI_AES_KEY));
    let raw = text.as_bytes();
    let pad = 16 - (raw.len() % 16);
    let mut buf = Vec::with_capacity(raw.len() + pad);
    buf.extend_from_slice(raw);
    buf.resize(raw.len() + pad, pad as u8);
    for chunk in buf.as_chunks_mut::<16>().0 {
        cipher.encrypt_block(GenericArray::from_mut_slice(chunk));
    }
    B64.encode(&buf).replace('/', "_").replace('+', "-")
}

/// 构造阿里云机器翻译 `TranslateGeneral` HMAC-SHA1 签名表单 POST 请求。
fn build_aliyun_request(req: &TranslationRequest, chunk: &str) -> Result<HttpRequest, IntegrationError> {
    let Some((ak, sk)) = req.api_key.split_once('@').map(|(a, b)| (a.trim(), b.trim())).filter(|(a, b)| !a.is_empty() && !b.is_empty()) else {
        return Err(IntegrationError::InvalidInput("阿里云机器翻译凭据格式应为 AccessKey ID@AccessKey Secret".into()));
    };
    let target = if req.target == TargetLang::En { "en" } else { "zh" };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut params = BTreeMap::from([
        ("AccessKeyId", ak.to_owned()), ("Action", "TranslateGeneral".into()), ("Format", "JSON".into()),
        ("FormatType", "text".into()), ("Scene", "general".into()), ("SignatureMethod", "HMAC-SHA1".into()),
        ("SignatureNonce", format!("{}-{}", now.as_nanos(), std::process::id())), ("SignatureVersion", "1.0".into()),
        ("SourceLanguage", "auto".into()), ("SourceText", chunk.to_owned()), ("TargetLanguage", target.into()),
        ("Timestamp", iso8601_utc(now.as_secs())), ("Version", "2018-10-12".into()),
    ]);
    let canonical = params.iter().map(|(k, v)| format!("{}={}", rfc3986_encode(k), rfc3986_encode(v))).collect::<Vec<_>>().join("&");
    let mut mac = Hmac::<Sha1>::new_from_slice(format!("{sk}&").as_bytes()).map_err(|e| IntegrationError::InvalidInput(e.to_string()))?;
    mac.update(format!("POST&%2F&{}", rfc3986_encode(&canonical)).as_bytes());
    params.insert("Signature", B64.encode(mac.finalize().into_bytes()));
    let body = params.iter().map(|(k, v)| format!("{}={}", rfc3986_encode(k), rfc3986_encode(v))).collect::<Vec<_>>().join("&");
    let mut headers = BTreeMap::new();
    headers.insert("Content-Type".into(), "application/x-www-form-urlencoded; charset=utf-8".into());
    let url = if req.endpoint.is_empty() { "https://mt.cn-hangzhou.aliyuncs.com/".into() } else { req.endpoint.clone() };
    Ok(HttpRequest { method: "POST".into(), url, headers, body: body.into_bytes() })
}

/// 构造 OpenAI / DeepSeek / Qwen 兼容大模型学术翻译请求。
fn build_openai_request(req: &TranslationRequest, chunk: &str) -> HttpRequest {
    let mut headers = BTreeMap::new();
    headers.insert("Content-Type".into(), "application/json".into());
    headers.insert("Authorization".into(), format!("Bearer {}", req.api_key.trim()));
    let target = if req.target == TargetLang::En { "English" } else { "Simplified Chinese" };
    let body = json!({
        "model": if req.model.trim().is_empty() { "gpt-4o-mini" } else { req.model.trim() },
        "temperature": 0.2,
        "messages": [
            { "role": "system", "content": format!("Translate the user text into {target}. Preserve academic terminology, citations, formulas, and paragraph breaks. Return only the translation.") },
            { "role": "user", "content": chunk }
        ]
    });
    let url = if req.endpoint.is_empty() { "https://api.openai.com/v1/chat/completions".into() } else { req.endpoint.clone() };
    HttpRequest { method: "POST".into(), url, headers, body: serde_json::to_vec(&body).unwrap_or_default() }
}

/// 按各真实服务商 JSON 契约解析译文文本。
pub(crate) fn parse_provider_response(provider: TranslationProvider, body: &str) -> Result<String, IntegrationError> {
    let val: Value = serde_json::from_str(body).map_err(|e| IntegrationError::Decode(format!("翻译响应非有效 JSON：{e}")))?;
    let text = match provider {
        TranslationProvider::Google => parse_google_json(&val),
        TranslationProvider::Tencent => val.get("auto_translation").and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"))
            .or_else(|| val.get("translation").and_then(Value::as_str).map(str::to_owned)),
        TranslationProvider::Volc => val.get("translation").and_then(Value::as_str).map(str::to_owned),
        TranslationProvider::Cnki => {
            if val.pointer("/data/isInputVerificationCode").and_then(Value::as_bool) == Some(true) {
                return Err(IntegrationError::Http("CNKI 翻译被临时限流，请到 dict.cnki.net 网页端完成一次人机验证后重试".into()));
            }
            val.pointer("/data/mResult").and_then(Value::as_str).map(str::to_owned)
        }
        TranslationProvider::MyMemory => return parse_mymemory_json(&val),
        TranslationProvider::Aliyun => {
            if let Some(code) = val.get("Code").and_then(Value::as_str).filter(|c| *c != "200") {
                return Err(IntegrationError::Http(val.get("Message").and_then(Value::as_str).unwrap_or(code).to_owned()));
            }
            val.pointer("/Data/Translated").or_else(|| val.pointer("/Data/translated")).and_then(Value::as_str).map(str::to_owned)
        }
        TranslationProvider::OpenAiCompatible => val.pointer("/choices/0/message/content").and_then(Value::as_str).map(str::to_owned),
    };
    let clean = text.as_deref().map(str::trim).unwrap_or("");
    if clean.is_empty() { return Err(IntegrationError::Decode("翻译服务未返回有效译文".into())); }
    Ok(clean.to_owned())
}

/// 解析 Google `translate_a/single` 嵌套句段数组（兼容简化 mock `{"translation": ...}`）。
fn parse_google_json(val: &Value) -> Option<String> {
    if let Some(rows) = val.as_array().and_then(|a| a.first()).and_then(Value::as_array) {
        let joined: String = rows.iter().filter_map(|r| r.as_array()?.first()?.as_str()).collect();
        if !joined.trim().is_empty() { return Some(joined); }
    }
    val.get("translation").and_then(Value::as_str).map(str::to_owned)
}

/// 解析 MyMemory 响应并在配额耗尽时返回明确中文提示。
fn parse_mymemory_json(val: &Value) -> Result<String, IntegrationError> {
    let detail = val.get("responseDetails").and_then(Value::as_str).unwrap_or("");
    if val.get("responseStatus").and_then(Value::as_i64) == Some(429) || detail.to_ascii_uppercase().contains("LIMIT") {
        return Err(IntegrationError::Http("MyMemory 免费额度已用完（匿名每日约 5000 字符），请切换火山/腾讯/CNKI 翻译".into()));
    }
    let out = val.pointer("/responseData/translatedText").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if out.is_empty() || out.to_ascii_uppercase().contains("QUERY LENGTH LIMIT") {
        return Err(IntegrationError::Decode("MyMemory 未返回有效译文".into()));
    }
    Ok(out.to_owned())
}

/// 移植自 `js/translate.js` 的 Google `tk` 签名算法（与 zotero-pdf-translate 字节一致）。
pub fn google_tk(text: &str) -> String {
    let rl = |mut a: u32, ops: &str| -> u32 {
        let b = ops.as_bytes();
        let mut c = 0;
        while c + 2 < b.len() {
            let d = if b[c + 2] >= b'a' { u32::from(b[c + 2] - 87) } else { u32::from(b[c + 2] - b'0') };
            let shifted = if b[c + 1] == b'+' { a >> d } else { a << d };
            a = if b[c] == b'+' { a.wrapping_add(shifted) } else { a ^ shifted };
            c += 3;
        }
        a
    };
    let mut a: u32 = 406_644;
    for &byte in text.as_bytes() {
        a = rl(a.wrapping_add(u32::from(byte)), "+-a^+6");
    }
    a = rl(a, "+-3^+b+-f") ^ 3_293_161_072;
    let lo = a % 1_000_000;
    format!("{lo}.{}", lo ^ 406_644)
}

/// 按 RFC 3986 百分号编码查询与签名参数。
fn rfc3986_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); }
        else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}

/// 将 Unix 秒转为阿里云签名所需 `YYYY-MM-DDTHH:MM:SSZ` UTC 时间串。
fn iso8601_utc(secs: u64) -> String {
    let (days, rem) = ((secs / 86_400) as i64 + 719_468, secs % 86_400);
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe as i64 + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

/// 从错误响应 JSON 中提取可读错误消息。
fn extract_error_detail(body: &str) -> String {
    let Ok(val) = serde_json::from_str::<Value>(body) else { return String::new() };
    val.pointer("/error/message").or_else(|| val.get("message")).or_else(|| val.get("Message"))
        .or_else(|| val.get("responseDetails")).and_then(Value::as_str).map(str::trim).unwrap_or("").to_owned()
}
