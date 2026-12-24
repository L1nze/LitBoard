//! 设置中心真实网络探测与调研库摘要回填执行器（基于纯 Rust `ureq`，支持本地桩测试）。

use crate::webdav_client::UreqHttpTransport;
use litboard_integrations::{
    HttpRequest, HttpTransport, JournalQuery, JournalRankProvider, JournalRankService, TargetLang,
    TranslationProvider, TranslationRequest, TranslationService,
};
use litboard_net::CancelToken;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;
#[path = "settings_abstract_backfill.rs"]
mod abstract_backfill;
pub use abstract_backfill::with_http as backfill_research_abstracts_with_http;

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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackfillReport {
    /// 扫描缺摘要文献数。
    pub scanned: usize,
    /// 实际开始联网尝试的文献数。
    pub attempted: usize,
    /// 成功回填并写入 `research.db` 的篇数。
    pub updated: usize,
    /// 未取得摘要或写入失败的篇数。
    pub failed: usize,
    /// 身份或摘要变化后保留原题录的篇数。
    pub skipped: usize,
    /// 是否因 HTTP 429 限流提前暂停。
    pub rate_limited: bool,
    /// 是否被用户主动取消。
    pub cancelled: bool,
    /// 是否达到批次时限。
    pub timed_out: bool,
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
    library_dir: &Path, email: &str, elsevier_key: &str,
    endpoints: &ServiceEndpoints, cancel: Option<CancelToken>,
) -> Result<BackfillReport, String> {
    abstract_backfill::run(library_dir,email,elsevier_key,endpoints,cancel)
}
