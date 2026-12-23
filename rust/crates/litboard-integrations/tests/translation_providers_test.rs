//! 7 大真实学术翻译服务商离线契约测试：URL/请求头/加密/签名与错误处理全面对齐 Electron 1.1.0。

#![forbid(unsafe_code)]

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use hmac::{Hmac, KeyInit, Mac};
use litboard_integrations::translation::{cnki_encrypt_words, google_tk};
use litboard_integrations::{
    HttpRequest, HttpResponse, HttpTransport, IntegrationError, TargetLang, TranslationProvider,
    TranslationRequest, TranslationService,
};
use serde_json::Value;
use sha1::Sha1;
use std::collections::BTreeMap;

/// 记录全部发出的 HTTP 请求并按队列返回预设响应的离线测试桩。
struct RecordingHttp {
    requests: Vec<HttpRequest>,
    responses: Vec<(u16, String)>,
}

impl RecordingHttp {
    /// 用预设 `(status, body)` 响应列表构造测试桩。
    fn with_responses(items: Vec<(u16, &str)>) -> Self {
        let responses = items.into_iter().rev().map(|(s, b)| (s, b.to_owned())).collect();
        Self { requests: Vec::new(), responses }
    }
}

impl HttpTransport for RecordingHttp {
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, IntegrationError> {
        self.requests.push(request);
        let (status, body) = self.responses.pop().unwrap_or((500, "{}".into()));
        Ok(HttpResponse { status, headers: BTreeMap::new(), body: body.into_bytes() })
    }
}

/// 构造指定服务商的标准测试请求。
fn mk_req(provider: TranslationProvider, text: &str, api_key: &str) -> TranslationRequest {
    TranslationRequest {
        provider,
        target: TargetLang::Zh,
        text: text.to_owned(),
        endpoint: String::new(),
        model: String::new(),
        api_key: api_key.to_owned(),
    }
}

/// 校验 CNKI AES-128-ECB 加密输出与 Node `crypto.createCipheriv('aes-128-ecb', '4e87183cfd3a45fe', null)` 字节一致。
#[test]
fn cnki_aes_and_google_tk_match_electron_node_vectors() {
    let vectors = [
        ("Hello world", "814953.678685", "o6lFoDA0PAqeFlRA72D96g=="),
        ("Attention is all you need.", "883474.741222", "PZduAkL9XoyeV_8NEC4Z7GFeO_aYTAg2w4E6_WMjElM="),
        ("中文学术测试：注意力机制", "221955.350071", "xoVr0GimOWfBeMQ2ewWjFhz9yQe1-DZUHwBPIEJVwk6fhe0xu43j6md-ApJ-wT_h"),
        (
            "Scaled Dot-Product Attention (Q, K, V) = softmax(QK^T / sqrt(d_k))V",
            "155175.289363",
            "rj73C8b3TcmZCS3B9bfrnmKPd6f7rS5YIi_Hi1fkODcAtuC07t7ZtR_7jWhpiYrJTUWRjVGh9epuAQzZkdilmflUzXtFdxvfWsi9PptPQ2Q=",
        ),
        ("a+b/c=d?e&f", "839373.719545", "1H8cqSIcPPeSHQ004L2MNg=="),
    ];
    for (text, exp_tk, exp_cnki) in vectors {
        assert_eq!(google_tk(text), exp_tk, "google_tk mismatch for {text}");
        assert_eq!(cnki_encrypt_words(text), exp_cnki, "cnki AES mismatch for {text}");
    }
}

/// 校验火山翻译与腾讯交互翻译的真实端点 URL、请求头、JSON 载荷与译文解析。
#[test]
fn volc_and_tencent_exact_wire_contracts() {
    let mut http = RecordingHttp::with_responses(vec![
        (200, r#"{"translation":"注意力机制"}"#),
        (200, r#"{"auto_translation":["注意力机制"]}"#),
    ]);
    let mut svc = TranslationService::new();
    let v = svc.translate(&mut http, &mk_req(TranslationProvider::Volc, "Attention", "")).expect("volc");
    assert_eq!(v.translation, "注意力机制");
    assert_eq!(http.requests[0].url, "https://translate.volcengine.com/crx/translate/v1/");
    let vbody: Value = serde_json::from_slice(&http.requests[0].body).expect("volc json");
    assert_eq!((vbody["source_language"].as_str(), vbody["target_language"].as_str()), (Some("auto"), Some("zh")));

    let t = svc.translate(&mut http, &mk_req(TranslationProvider::Tencent, "Attention", "")).expect("tencent");
    assert_eq!(t.translation, "注意力机制");
    assert_eq!(http.requests[1].url, "https://transmart.qq.com/api/imt");
    assert_eq!(http.requests[1].headers.get("Referer").map(String::as_str), Some("https://transmart.qq.com/zh-CN/index"));
    let tbody: Value = serde_json::from_slice(&http.requests[1].body).expect("tencent json");
    assert_eq!(tbody["header"]["fn"].as_str(), Some("auto_translation"));
    assert_eq!(tbody["source"]["text_list"][0].as_str(), Some("Attention"));
}

/// 校验 CNKI 令牌获取、浏览器防 WAF 头、AES 加密正文及人机验证限流报错。
#[test]
fn cnki_token_headers_aes_payload_and_captcha_error() {
    let mut http = RecordingHttp::with_responses(vec![
        (200, r#"{"code":200,"data":"tok_cnki_01"}"#),
        (200, r#"{"code":200,"data":{"mResult":"缩放点积注意力"}}"#),
        (200, r#"{"code":200,"data":"tok_cnki_02"}"#),
        (200, r#"{"code":200,"data":{"isInputVerificationCode":true}}"#),
    ]);
    let mut req = mk_req(TranslationProvider::Cnki, "Attention is all you need.", "");
    req.endpoint = "https://mock.cnki.local/fyzs-front-api".into();
    let mut svc = TranslationService::new();
    let res = svc.translate(&mut http, &req).expect("cnki ok");
    assert_eq!(res.translation, "缩放点积注意力");
    assert_eq!(http.requests[0].url, "https://mock.cnki.local/fyzs-front-api/getToken");
    assert_eq!(http.requests[0].headers.get("Origin").map(String::as_str), Some("https://dict.cnki.net"));
    assert_eq!(http.requests[1].headers.get("Token").map(String::as_str), Some("tok_cnki_01"));
    let payload: Value = serde_json::from_slice(&http.requests[1].body).expect("cnki body");
    assert_eq!(payload["words"].as_str(), Some("PZduAkL9XoyeV_8NEC4Z7GFeO_aYTAg2w4E6_WMjElM="));

    req.text = "Another sentence.".into();
    let err = svc.translate(&mut http, &req).expect_err("captcha must err");
    assert!(err.to_string().contains("人机验证"));
}

/// 校验 Google 嵌套句段解析与 MyMemory 查询参数及 429 配额耗尽提示。
#[test]
fn google_and_mymemory_contracts_and_quota_errors() {
    let mut http = RecordingHttp::with_responses(vec![
        (200, r#"[[["第一句。","First.",null,null,1],["第二句。","Second.",null,null,1]]]"#),
        (200, r#"{"responseStatus":200,"responseData":{"translatedText":"测试译文"}}"#),
        (429, r#"{"responseStatus":429,"responseDetails":"MYMEMORY WARNING: YOU USED ALL AVAILABLE FREE TRANSLATIONS"}"#),
        (429, "<html>Too Many Requests</html>"),
    ]);
    let mut svc = TranslationService::new();
    let g = svc.translate(&mut http, &mk_req(TranslationProvider::Google, "Hello world", "")).expect("google");
    assert_eq!(g.translation, "第一句。第二句。");
    assert!(http.requests[0].url.contains("client=gtx&sl=auto&tl=zh-CN&dt=t&tk=814953.678685&q=Hello%20world"));

    let m = svc.translate(&mut http, &mk_req(TranslationProvider::MyMemory, "Hello world", "")).expect("mymemory");
    assert_eq!(m.translation, "测试译文");
    assert!(http.requests[1].url.contains("langpair=Autodetect%7Czh-CN"));

    let quota_err = svc.translate(&mut http, &mk_req(TranslationProvider::MyMemory, "Quota check", "")).expect_err("429");
    assert!(quota_err.to_string().contains("免费额度"));
    let g429 = svc.translate(&mut http, &mk_req(TranslationProvider::Google, "Rate limit check", "")).expect_err("g429");
    assert!(g429.to_string().contains("429"));
}

/// 校验阿里云 HMAC-SHA1 表单签名可独立复算验证，以及格式错误与服务端错误码处理。
#[test]
fn aliyun_hmac_sha1_signature_and_error_handling() {
    let mut http = RecordingHttp::with_responses(vec![
        (200, r#"{"Code":"200","Data":{"Translated":"局部优先架构"}}"#),
        (200, r#"{"Code":"InvalidAccessKeyId.NotFound","Message":"Specified access key is not found"}"#),
    ]);
    let mut svc = TranslationService::new();
    let ok = svc.translate(&mut http, &mk_req(TranslationProvider::Aliyun, "Local-first", "ak123@sk456")).expect("aliyun");
    assert_eq!(ok.translation, "局部优先架构");
    assert_eq!(http.requests[0].url, "https://mt.cn-hangzhou.aliyuncs.com/");
    verify_aliyun_hmac_signature(&http.requests[0].body, "sk456");

    let bad_cred = svc.translate(&mut http, &mk_req(TranslationProvider::Aliyun, "Hi", "missing_sep")).expect_err("bad cred");
    assert!(bad_cred.to_string().contains("AccessKey ID@AccessKey Secret"));
    let api_err = svc.translate(&mut http, &mk_req(TranslationProvider::Aliyun, "Bad key", "ak@sk")).expect_err("code err");
    assert!(api_err.to_string().contains("not found"));
}

/// 从阿里云表单正文中提取 `Signature` 并独立复算 `HMAC-SHA1(sk&, "POST&%2F&" + canonical)`。
fn verify_aliyun_hmac_signature(body: &[u8], secret: &str) {
    let form = std::str::from_utf8(body).expect("utf8 form");
    let mut sig = String::new();
    let mut pairs = Vec::new();
    for item in form.split('&') {
        let (k, v) = item.split_once('=').expect("kv");
        if k == "Signature" { sig = percent_decode(v); } else { pairs.push(format!("{k}={v}")); }
    }
    assert!(!sig.is_empty(), "Signature missing");
    let canonical = pairs.join("&");
    let mut mac = Hmac::<Sha1>::new_from_slice(format!("{secret}&").as_bytes()).expect("hmac");
    mac.update(format!("POST&%2F&{}", rfc3986(&canonical)).as_bytes());
    assert_eq!(sig, B64.encode(mac.finalize().into_bytes()), "Aliyun HMAC-SHA1 signature mismatch");
}

/// 校验 OpenAI / DeepSeek / Qwen 大模型翻译请求体、Bearer 鉴权与非 2xx 错误详情提取。
#[test]
fn openai_compatible_llm_contract_and_http_error_detail() {
    let mut http = RecordingHttp::with_responses(vec![
        (200, r#"{"choices":[{"message":{"content":"学术译文输出"}}]}"#),
        (401, r#"{"error":{"message":"Invalid API key"}}"#),
    ]);
    let mut req = mk_req(TranslationProvider::OpenAiCompatible, "Academic text", "sk-deepseek-1");
    req.endpoint = "https://api.deepseek.com/v1/chat/completions".into();
    req.model = "deepseek-chat".into();
    let mut svc = TranslationService::new();
    let res = svc.translate(&mut http, &req).expect("llm");
    assert_eq!(res.translation, "学术译文输出");
    assert_eq!(http.requests[0].headers.get("Authorization").map(String::as_str), Some("Bearer sk-deepseek-1"));
    let body: Value = serde_json::from_slice(&http.requests[0].body).expect("llm json");
    assert_eq!(body["model"].as_str(), Some("deepseek-chat"));

    req.text = "Unauthorized check".into();
    let err = svc.translate(&mut http, &req).expect_err("401");
    assert!(err.to_string().contains("401") && err.to_string().contains("Invalid API key"));
}

/// 按 RFC 3986 百分号编码（用于独立验证阿里云签名串）。
fn rfc3986(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); }
        else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}

/// 解码 `%XX` 百分号编码（用于提取阿里云 `Signature`）。
fn percent_decode(s: &str) -> String {
    let (bytes, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).expect("utf8")
}

/// 更换兼容端点或模型后不能复用旧译文。
#[test]
fn cache_separates_model_and_endpoint() {
    let mut http = RecordingHttp::with_responses(vec![
        (200, r#"{"choices":[{"message":{"content":"甲"}}]}"#),
        (200, r#"{"choices":[{"message":{"content":"乙"}}]}"#),
        (200, r#"{"choices":[{"message":{"content":"丙"}}]}"#),
    ]);
    let mut req = mk_req(TranslationProvider::OpenAiCompatible, "Paper", "mock");
    let mut svc = TranslationService::new();
    for (host, model, expected) in [("a","x","甲"), ("b","x","乙"), ("b","y","丙")] {
        req.endpoint = format!("https://{host}.example.com/chat/completions");
        req.model = model.into();
        assert_eq!(svc.translate(&mut http, &req).unwrap().translation, expected);
        assert!(svc.translate(&mut http, &req).unwrap().from_cache);
    }
    assert_eq!(http.requests.len(), 3);
}

/// 验证所有免费接口使用浏览器兼容请求头。
#[test]
fn browser_headers_for_free_providers() {
    use TranslationProvider::*;
    for provider in [Volc, Google, MyMemory, Tencent, Cnki] {
        let mut req = mk_req(provider, "Selected text", "");
        req.endpoint = "https://mock.example.org".into();
        let mut http = RecordingHttp::with_responses(vec![(200, r#"{"code":200,"data":"token"}"#), (403, "{}")]);
        let _ = TranslationService::new().translate(&mut http, &req);
        assert_eq!(http.requests.len(), if provider == Cnki { 2 } else { 1 });
        for req in http.requests {
            assert!(req.headers["User-Agent"].starts_with("Mozilla/"));
            assert!(req.headers["Accept"].contains("application/json"));
        }
    }
}
