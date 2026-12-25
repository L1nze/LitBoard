//! 在线元数据 HTTP 客户端（ureq + rustls）、凭据配置与 Crossref / OpenAlex / Semantic Scholar 检索解析器。

use litboard_integrations::{
    HttpRequest, HttpResponse, HttpTransport, IntegrationError, JournalQuery, JournalRankProvider,
    JournalRankService,
};
use litboard_model::{JournalRankSnapshot, PaperSnapshot};
#[path = "enrich_metadata.rs"]
mod metadata;
#[path = "enrich_lookup.rs"]
mod lookup;
pub(crate) use lookup::{lookup_by_arxiv, lookup_by_doi, lookup_by_doi_for_paper, lookup_by_title_matching};
#[cfg(test)]
pub(crate) use metadata::clean_remote_title;
use lookup::{lookup_by_isbn, lookup_by_pmid, detect_isbn, detect_pmid};
use std::collections::BTreeMap;
use std::time::Duration;

/// 期刊分区 7 天缓存跳过窗口（毫秒）。
pub const JOURNAL_RANK_SKIP_MS: i64 = 7 * 24 * 3600 * 1000;

/// 可替换的 HTTP 文本客户端抽象（生产用 `UreqHttpClient`，测试可注入桩）。
pub trait EnrichHttpClient: Send + Sync {
    /// 发起 GET 请求并返回 `(HTTP 状态码, UTF-8 文本)`。
    fn get_text(&self, url: &str, headers: &[(&str, &str)]) -> Result<(u16, String), String>;
    /// 发起 POST 请求并返回 `(HTTP 状态码, UTF-8 文本)`。
    fn post_text(&self, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<(u16, String), String>;
}

/// 基于纯 Rust `ureq` + `rustls` 的 HTTPS 客户端。
pub struct UreqHttpClient {
    agent: ureq::Agent,
}

impl Default for UreqHttpClient {
    fn default() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(15))
            .user_agent("LitBoard/0.2 (https://litboard.local; mailto:litboard@local)")
            .build();
        Self { agent }
    }
}

impl EnrichHttpClient for UreqHttpClient {
    /// 发起 GET 文本请求并按需复用内置代理兜底。
    fn get_text(&self, url: &str, headers: &[(&str, &str)]) -> Result<(u16, String), String> {
        self.send_text("GET", url, headers, None)
    }

    /// 发起 POST 文本请求并按需复用内置代理兜底。
    fn post_text(&self, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<(u16, String), String> {
        self.send_text("POST", url, headers, Some(body))
    }
}

impl UreqHttpClient {
    /// 内置官方服务强制走安全通道与 DoH/直连回退（代理配置错误不降级到无保护通道）。
    fn send_text(&self, method: &str, url: &str, headers: &[(&str, &str)], body: Option<&[u8]>) -> Result<(u16, String), String> {
        let run = |req: ureq::Request| -> Result<ureq::Response, Box<ureq::Error>> {
            let req = headers.iter().fold(req, |r, &(k, v)| r.set(k, v));
            match body { Some(bytes) => req.send_bytes(bytes), None => req.call() }.map_err(Box::new)
        };
        if litboard_net::is_builtin_url(url) {
            let req = litboard_net::builtin_request(method, url, 15)?;
            let res = run(req);
            if res.as_ref().is_err_and(|e| matches!(**e, ureq::Error::Transport(_)))
                && litboard_net::builtin_uses_proxy(url)
                && let Ok(direct) = litboard_net::builtin_request_direct(method, url, 15)
            {
                return decode_ureq_result(run(direct).map_err(|e| *e));
            }
            return decode_ureq_result(res.map_err(|e| *e));
        }
        decode_ureq_result(run(self.agent.request(method, url)).map_err(|e| *e))
    }
}

/// 解码 `ureq` 响应为统一 `(status, body)` 结构。
fn decode_ureq_result(res: Result<ureq::Response, ureq::Error>) -> Result<(u16, String), String> {
    match res {
        Ok(resp) => Ok((resp.status(), resp.into_string().unwrap_or_default())),
        Err(ureq::Error::Status(code, resp)) => Ok((code, resp.into_string().unwrap_or_default())),
        Err(ureq::Error::Transport(e)) => Err(format!("网络请求失败：{e}")),
    }
}

/// 单篇在线检索返回的标准化元数据补丁。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnrichedMetadata {
    #[doc = "标题。"] pub title: String,
    #[doc = "作者列表。"] pub authors: Vec<String>,
    #[doc = "发表年份。"] pub year: Option<i64>,
    #[doc = "期刊或会议名称。"] pub venue: String,
    #[doc = "DOI。"] pub doi: String,
    #[doc = "摘要正文。"] pub abstract_text: String,
    #[doc = "落地页链接。"] pub url: String,
    #[doc = "被引次数。"] pub citations: Option<i64>,
    #[doc = "被引次数的实际来源。"] pub citation_source: String,
    #[doc = "期刊卷。"] pub volume: String,
    #[doc = "期号。"] pub issue: String,
    #[doc = "页码。"] pub pages: String,
    #[doc = "期刊标识。"] pub issn: String,
    #[doc = "出版社。"] pub publisher: String,
    #[doc = "ISBN。"] pub isbn: String,
    #[doc = "开放获取链接。"] pub oa_url: String,
    #[doc = "OpenAlex 标识。"] pub openalex_id: String,
    #[doc = "命中来源渠道名。"] pub source: String,
}

/// 在线补全与期刊分区凭据配置（OpenAlex 礼貌池邮箱/Key、Semantic Scholar Key、期刊分区服务商与 Key）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnrichCredentials {
    #[doc = "OpenAlex polite pool 邮箱（附加 `mailto=` 参数提升配额）。"] pub openalex_email: String,
    #[doc = "OpenAlex API Key（可选，附加 `api_key=` 参数）。"] pub openalex_api_key: String,
    #[doc = "Semantic Scholar API Key（可选，写入 `x-api-key` 请求头）。"] pub s2_api_key: String,
    #[doc = "期刊分区数据源（SciGreat / EasyScholar）。"] pub journal_provider: JournalRankProvider,
    #[doc = "期刊分区接口 API Key。"] pub journal_api_key: String,
}

impl EnrichCredentials {
    /// 为 OpenAlex 请求 URL 追加 `mailto` 与 `api_key` 查询参数。
    pub fn append_openalex_params(&self, base_url: &str) -> String {
        let mut url = base_url.to_owned();
        let mut sep = if url.contains('?') { '&' } else { '?' };
        if !self.openalex_email.trim().is_empty() {
            url.push_str(&format!("{sep}mailto={}", percent_encode(self.openalex_email.trim())));
            sep = '&';
        }
        if !self.openalex_api_key.trim().is_empty() {
            url.push_str(&format!("{sep}api_key={}", percent_encode(self.openalex_api_key.trim())));
        }
        url
    }

    /// 构造 Semantic Scholar 可选 `x-api-key` 请求头切片。
    pub fn s2_headers(&self) -> Vec<(&str, &str)> {
        if self.s2_api_key.trim().is_empty() {
            Vec::new()
        } else {
            vec![("x-api-key", self.s2_api_key.trim())]
        }
    }

    /// 提取期刊分区配置子结构。
    pub fn journal_config(&self) -> JournalRankConfig {
        JournalRankConfig {
            provider: self.journal_provider,
            api_key: self.journal_api_key.clone(),
        }
    }
}

/// 批量补全使用的可选期刊分区配置。
#[derive(Debug, Clone, Default)]
pub struct JournalRankConfig {
    #[doc = "服务商（SciGreat / EasyScholar）。"] pub provider: JournalRankProvider,
    #[doc = "接口 API Key（为空时跳过分区查询）。"] pub api_key: String,
}

/// 按标识符或可信题名检索元数据。
pub fn lookup_metadata(
    client: &dyn EnrichHttpClient,
    raw_query: &str,
    creds: &EnrichCredentials,
) -> Result<EnrichedMetadata, String> {
    let q = raw_query.trim();
    if q.is_empty() {
        return Err("请输入 DOI、arXiv ID、PMID、ISBN 或论文标题".into());
    }
    if let Some(doi) = detect_doi(q) { return lookup_by_doi(client, &doi, creds); }
    if let Some(arxiv) = detect_arxiv_id(q) { return lookup_by_arxiv(client, &arxiv, creds); }
    if let Some(isbn) = detect_isbn(q) { return lookup_by_isbn(client, &isbn); }
    if let Some(pmid) = detect_pmid(q) { return lookup_by_pmid(client, &pmid); }
    lookup_by_title_matching(client, q, creds, |_| true)
}

/// 查询期刊分区（自动跳过 7 天内已查项，未配置 API Key 时返回 `Ok(None)`）。
pub fn query_journal_rank_with_cooldown(
    client: &dyn EnrichHttpClient,
    paper: &PaperSnapshot,
    jcfg: &JournalRankConfig,
    now_ms: i64,
) -> Result<Option<JournalRankSnapshot>, String> {
    if jcfg.api_key.trim().is_empty() || paper.venue.trim().is_empty() {
        return Ok(None);
    }
    if let Some(checked) = paper.journal_rank_checked_at
        && paper.journal_rank.as_ref().is_some_and(litboard_integrations::has_journal_rank_data)
        && now_ms.saturating_sub(checked) < JOURNAL_RANK_SKIP_MS
    {
        return Ok(None);
    }
    let mut adapter = ClientTransportAdapter(client);
    let q = JournalQuery {
        provider: jcfg.provider,
        journal: paper.venue.clone(),
        issn: if !paper.issn.is_empty() { vec![paper.issn.clone()] } else { Vec::new() },
        api_key: jcfg.api_key.clone(),
        now_ms,
    };
    JournalRankService::query(&mut adapter, &q).map(Some).map_err(|e| e.to_string())
}

/// 识别裸 DOI 与 DOI 链接。
pub(crate) fn detect_doi(raw: &str) -> Option<String> {
    let cleaned = litboard_research::normalize_doi(raw);
    if !cleaned.is_empty() { return Some(cleaned); }
    crate::pdf_direct_import::extract_doi_from_text(raw).filter(|doi| !litboard_research::normalize_doi(doi).is_empty())
}

/// 识别现代 arXiv 编号及版本后缀。
fn detect_arxiv_id(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let id = lower.strip_prefix("arxiv:").unwrap_or(&lower).trim();
    let id = id.strip_prefix("https://arxiv.org/abs/").unwrap_or(id);
    let (base, version) = id.split_once('v').unwrap_or((id, ""));
    if !version.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let (left, right) = base.split_once('.')?;
    (left.len() == 4 && (4..=5).contains(&right.len())
        && left.bytes().chain(right.bytes()).all(|b| b.is_ascii_digit())).then(|| base.to_owned())
}


/// 对 URL 查询参数执行 RFC 3986 百分号编码。
pub(crate) fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

struct ClientTransportAdapter<'a>(&'a dyn EnrichHttpClient);

impl HttpTransport for ClientTransportAdapter<'_> {
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, IntegrationError> {
        let hdrs: Vec<(&str, &str)> = request.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let res = if request.method.eq_ignore_ascii_case("POST") {
            self.0.post_text(&request.url, &hdrs, &request.body)
        } else {
            self.0.get_text(&request.url, &hdrs)
        };
        let (status, text) = res.map_err(IntegrationError::Http)?;
        Ok(HttpResponse { status, headers: BTreeMap::new(), body: text.into_bytes() })
    }
}
