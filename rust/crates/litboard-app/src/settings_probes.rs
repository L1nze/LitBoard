//! 设置中心真实网络探测与调研库摘要回填执行器（基于纯 Rust `ureq`，支持本地桩测试）。

use crate::webdav_client::UreqHttpTransport;
use litboard_integrations::{
    HttpRequest, HttpTransport, JournalQuery, JournalRankProvider, JournalRankService, TargetLang,
    TranslationProvider, TranslationRequest, TranslationService,
};
use litboard_net::CancelToken;
use litboard_research::{ResearchDb, WorkQuery, WorkTextPatch, abstract_from_inverted_index};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Instant;

/// 外部学术与集成服务的基址配置（生产走官方 HTTPS，测试可覆写为 `127.0.0.1` 桩）。
#[derive(Debug, Clone)]
pub struct ServiceEndpoints {
    /// OpenAlex API 基址。
    pub openalex_base: String,
    /// Crossref API 基址。
    pub crossref_base: String,
    /// Elsevier API 基址。
    pub elsevier_base: String,
    /// 通用 URL 前缀重定向表（供翻译与期刊分区测试重定向至本地桩）。
    pub url_rewrites: Vec<(String, String)>,
}

impl Default for ServiceEndpoints {
    fn default() -> Self {
        Self {
            openalex_base: "https://api.openalex.org".into(),
            crossref_base: "https://api.crossref.org".into(),
            elsevier_base: "https://api.elsevier.com".into(),
            url_rewrites: Vec::new(),
        }
    }
}

/// 单批摘要回填执行报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackfillReport {
    /// 扫描缺摘要文献数。
    pub scanned: usize,
    /// 成功回填并写入 `research.db` 的篇数。
    pub updated: usize,
    /// 是否因 HTTP 429 限流提前暂停。
    pub rate_limited: bool,
    /// 是否被用户主动取消。
    pub cancelled: bool,
}

/// 绕过缓存探测指定翻译服务。
pub fn probe_translator_real(
    provider_id: &str,
    target_id: &str,
    model: &str,
    api_key: &str,
    endpoints: &ServiceEndpoints,
    cancel: Option<CancelToken>,
) -> Result<String, String> {
    let (provider, default_ep) = map_translator_provider(provider_id);
    let target = if target_id.eq_ignore_ascii_case("en") { TargetLang::En } else { TargetLang::Zh };
    let req = TranslationRequest {
        provider, target, text: String::new(),
        endpoint: default_ep.to_owned(),
        model: model.to_owned(),
        api_key: api_key.to_owned(),
    };
    let service = TranslationService::new();
    let res = if endpoints.url_rewrites.is_empty() {
        let mut transport = crate::live_update::guarded_http::TranslationTransport {
            local: false, builtin: provider.is_free(), cancel,
        };
        service.test_connection(&mut transport, &req)
    } else {
        service.test_connection(&mut UreqHttpTransport::new(cancel, endpoints.url_rewrites.clone()), &req)
    }.map_err(|e| e.to_string())?;
    let sample: String = res.translation.chars().take(48).collect();
    Ok(format!("翻译连接正常 [{provider_id}]：{sample}"))
}

/// 将设置页翻译服务商 ID 映射为 `TranslationProvider` 及默认端点。
fn map_translator_provider(id: &str) -> (TranslationProvider, &'static str) {
    match id {
        "google" => (TranslationProvider::Google, ""),
        "tencent" => (TranslationProvider::Tencent, ""),
        "cnki" => (TranslationProvider::Cnki, ""),
        "mymemory" => (TranslationProvider::MyMemory, ""),
        "aliyun" => (TranslationProvider::Aliyun, ""),
        "openai" => (TranslationProvider::OpenAiCompatible, "https://api.openai.com/v1/chat/completions"),
        "deepseek" => (TranslationProvider::OpenAiCompatible, "https://api.deepseek.com/v1/chat/completions"),
        "qwen" => (TranslationProvider::OpenAiCompatible, "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions"),
        _ => (TranslationProvider::Volc, ""),
    }
}

/// 真实用 `"Nature"` 调用 `JournalRankService::query` 验证期刊分区 API。
pub fn probe_journal_rank_real(
    provider_id: &str,
    api_key: &str,
    now_ms: i64,
    endpoints: &ServiceEndpoints,
    cancel: Option<CancelToken>,
) -> Result<String, String> {
    let provider = if provider_id == "easyscholar" {
        JournalRankProvider::EasyScholar
    } else {
        JournalRankProvider::SciGreat
    };
    let query = JournalQuery {
        provider,
        journal: "Nature".into(),
        issn: vec!["0028-0836".into()],
        api_key: api_key.to_owned(),
        now_ms,
    };
    let mut transport = UreqHttpTransport::new(cancel, endpoints.url_rewrites.clone());
    let rank = JournalRankService::query(&mut transport, &query).map_err(|e| e.to_string())?;
    let mut parts = Vec::new();
    if !rank.jcr.is_empty() { parts.push(format!("JCR {}", rank.jcr)); }
    if !rank.cas.is_empty() { parts.push(format!("中科院 {}", rank.cas)); }
    if let Some(imf) = rank.imf { parts.push(format!("IF {imf:.1}")); }
    let detail = if parts.is_empty() { "接口连通".into() } else { parts.join(" · ") };
    Ok(format!("期刊分区 [{provider_id}] Nature 查询成功：{detail}"))
}

/// 真实探测 OpenAlex 与 Crossref polite pool 连通性与响应耗时。
pub fn probe_research_sources_real(
    email: &str,
    openalex_key: &str,
    endpoints: &ServiceEndpoints,
    cancel: Option<CancelToken>,
) -> Result<String, String> {
    let mut transport = UreqHttpTransport::new(cancel, endpoints.url_rewrites.clone());
    let oa_status = ping_openalex(&mut transport, &endpoints.openalex_base, email, openalex_key);
    let cr_status = ping_crossref(&mut transport, &endpoints.crossref_base, email);
    Ok(format!("OpenAlex：{oa_status} · Crossref：{cr_status}"))
}

/// 发送轻量探测请求检查 OpenAlex 可达性。
fn ping_openalex(transport: &mut UreqHttpTransport, base: &str, email: &str, key: &str) -> String {
    let mut url = format!("{}/works?per-page=1", base.trim_end_matches('/'));
    if !email.trim().is_empty() { url.push_str(&format!("&mailto={}", email.trim())); }
    if !key.trim().is_empty() { url.push_str(&format!("&api_key={}", key.trim())); }
    let t0 = Instant::now();
    match transport.send(HttpRequest { method: "GET".into(), url, headers: BTreeMap::new(), body: Vec::new() }) {
        Ok(r) if r.is_success() => format!("HTTP {} ({}ms)", r.status, t0.elapsed().as_millis()),
        Ok(r) => format!("HTTP {}", r.status),
        Err(e) => format!("失败({e})"),
    }
}

/// 发送轻量探测请求检查 Crossref polite pool 可达性。
fn ping_crossref(transport: &mut UreqHttpTransport, base: &str, email: &str) -> String {
    let mut url = format!("{}/works?rows=1", base.trim_end_matches('/'));
    if !email.trim().is_empty() { url.push_str(&format!("&mailto={}", email.trim())); }
    let t0 = Instant::now();
    match transport.send(HttpRequest { method: "GET".into(), url, headers: BTreeMap::new(), body: Vec::new() }) {
        Ok(r) if r.is_success() => format!("HTTP {} ({}ms)", r.status, t0.elapsed().as_millis()),
        Ok(r) => format!("HTTP {}", r.status),
        Err(e) => format!("失败({e})"),
    }
}

/// 从 `ResearchDb` 扫描最多 100 篇缺摘要文献，依次经 Crossref/OpenAlex/Elsevier 回填并写库。
pub fn backfill_research_abstracts_real(
    config_dir: &Path,
    email: &str,
    elsevier_key: &str,
    endpoints: &ServiceEndpoints,
    cancel: Option<CancelToken>,
) -> Result<BackfillReport, String> {
    let mut db = ResearchDb::open(&config_dir.join("research")).map_err(|e| e.to_string())?;
    let res = db.query_works(&WorkQuery { limit: 100, ..WorkQuery::default() }).map_err(|e| e.to_string())?;
    let candidates: Vec<(String, String)> = res.works.into_iter()
        .filter(|w| w.abstract_text.trim().is_empty() && !w.doi.trim().is_empty())
        .map(|w| (w.id, w.doi))
        .collect();
    let mut report = BackfillReport { scanned: candidates.len(), updated: 0, rate_limited: false, cancelled: false };
    let mut transport = UreqHttpTransport::new(cancel.clone(), endpoints.url_rewrites.clone());
    for (work_id, doi) in candidates {
        if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            report.cancelled = true;
            break;
        }
        match fetch_abstract_cascade(&mut transport, &doi, email, elsevier_key, endpoints) {
            Ok(Some((abs, src))) => {
                let patch = WorkTextPatch { title: None, abstract_text: Some(abs) };
                if db.update_work_text(&work_id, &patch, src).map_err(|e| e.to_string())? {
                    report.updated += 1;
                }
            }
            Ok(None) => {}
            Err(true) => { report.rate_limited = true; break; }
            Err(false) => {}
        }
    }
    Ok(report)
}

/// 依次向 Crossref → OpenAlex → Elsevier 请求单篇 DOI 摘要；返回 `Err(true)` 表示 429 限流。
fn fetch_abstract_cascade(
    transport: &mut UreqHttpTransport,
    doi: &str,
    email: &str,
    elsevier_key: &str,
    ep: &ServiceEndpoints,
) -> Result<Option<(String, &'static str)>, bool> {
    if let Some(abs) = fetch_crossref_abstract(transport, &ep.crossref_base, doi, email)? {
        return Ok(Some((abs, "crossref")));
    }
    if let Some(abs) = fetch_openalex_abstract(transport, &ep.openalex_base, doi, email)? {
        return Ok(Some((abs, "openalex")));
    }
    if !elsevier_key.trim().is_empty()
        && let Some(abs) = fetch_elsevier_abstract(transport, &ep.elsevier_base, doi, elsevier_key)?
    {
        return Ok(Some((abs, "elsevier")));
    }
    Ok(None)
}

/// 向 Crossref 请求 DOI 摘要并清洗 JATS XML 标签。
fn fetch_crossref_abstract(
    transport: &mut UreqHttpTransport,
    base: &str,
    doi: &str,
    email: &str,
) -> Result<Option<String>, bool> {
    let mut url = format!("{}/works/{doi}", base.trim_end_matches('/'));
    if !email.trim().is_empty() { url.push_str(&format!("?mailto={}", email.trim())); }
    let resp = transport.send(HttpRequest { method: "GET".into(), url, headers: BTreeMap::new(), body: Vec::new() }).map_err(|_| false)?;
    if resp.status == 429 { return Err(true); }
    if !resp.is_success() { return Ok(None); }
    let val: Value = serde_json::from_slice(&resp.body).map_err(|_| false)?;
    let raw = val.pointer("/message/abstract").and_then(Value::as_str).unwrap_or("");
    let cleaned = strip_xml_tags(raw);
    Ok((!cleaned.is_empty()).then_some(cleaned))
}

/// 向 OpenAlex 请求 DOI 倒排摘要并还原为连续纯文本。
fn fetch_openalex_abstract(
    transport: &mut UreqHttpTransport,
    base: &str,
    doi: &str,
    email: &str,
) -> Result<Option<String>, bool> {
    let mut url = format!("{}/works/https://doi.org/{doi}", base.trim_end_matches('/'));
    if !email.trim().is_empty() { url.push_str(&format!("?mailto={}", email.trim())); }
    let resp = transport.send(HttpRequest { method: "GET".into(), url, headers: BTreeMap::new(), body: Vec::new() }).map_err(|_| false)?;
    if resp.status == 429 { return Err(true); }
    if !resp.is_success() { return Ok(None); }
    let val: Value = serde_json::from_slice(&resp.body).map_err(|_| false)?;
    let Some(obj) = val.get("abstract_inverted_index").and_then(Value::as_object) else { return Ok(None) };
    let mut inv: HashMap<String, Vec<usize>> = HashMap::new();
    for (word, arr) in obj {
        if let Some(pos) = arr.as_array() {
            inv.insert(word.clone(), pos.iter().filter_map(|n| n.as_u64().map(|u| u as usize)).collect());
        }
    }
    let text = abstract_from_inverted_index(&inv);
    Ok((!text.trim().is_empty()).then_some(text))
}

/// 向 Elsevier API 请求 DOI 摘要。
fn fetch_elsevier_abstract(
    transport: &mut UreqHttpTransport,
    base: &str,
    doi: &str,
    api_key: &str,
) -> Result<Option<String>, bool> {
    let url = format!("{}/content/abstract/doi/{doi}", base.trim_end_matches('/'));
    let mut headers = BTreeMap::new();
    headers.insert("X-ELS-APIKey".into(), api_key.trim().to_owned());
    headers.insert("Accept".into(), "application/json".into());
    let resp = transport.send(HttpRequest { method: "GET".into(), url, headers, body: Vec::new() }).map_err(|_| false)?;
    if resp.status == 429 { return Err(true); }
    if !resp.is_success() { return Ok(None); }
    let val: Value = serde_json::from_slice(&resp.body).map_err(|_| false)?;
    let raw = val.pointer("/abstracts-retrieval-response/coredata/dc:description").and_then(Value::as_str).unwrap_or("");
    let cleaned = strip_xml_tags(raw);
    Ok((!cleaned.is_empty()).then_some(cleaned))
}

/// 去除 Crossref / Elsevier 返回文本中的轻量 XML/HTML 标签。
fn strip_xml_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
