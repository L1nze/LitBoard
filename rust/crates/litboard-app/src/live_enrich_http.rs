//! 在线元数据 HTTP 客户端（ureq + rustls）、凭据配置与 Crossref / OpenAlex / Semantic Scholar 检索解析器。

use litboard_integrations::{
    HttpRequest, HttpResponse, HttpTransport, IntegrationError, JournalQuery, JournalRankProvider,
    JournalRankService,
};
use litboard_model::{JournalRankSnapshot, PaperSnapshot};
use litboard_research::{
    ResearchWork, normalize_crossref_work, normalize_openalex_work, normalize_s2_work,
};
use serde_json::Value;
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
    fn get_text(&self, url: &str, headers: &[(&str, &str)]) -> Result<(u16, String), String> {
        let mut req = self.agent.get(url);
        for &(k, v) in headers {
            req = req.set(k, v);
        }
        decode_ureq_result(req.call())
    }

    fn post_text(&self, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<(u16, String), String> {
        let mut req = self.agent.post(url);
        for &(k, v) in headers {
            req = req.set(k, v);
        }
        decode_ureq_result(req.send_bytes(body))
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

/// 按 DOI / arXiv ID / 标题自动路由至 Crossref / OpenAlex / Semantic Scholar 并携带用户凭据。
pub fn lookup_metadata(
    client: &dyn EnrichHttpClient,
    raw_query: &str,
    creds: &EnrichCredentials,
) -> Result<EnrichedMetadata, String> {
    let q = raw_query.trim();
    if q.is_empty() {
        return Err("请输入 DOI、arXiv ID 或论文标题".into());
    }
    if let Some(doi) = detect_doi(q) {
        return lookup_by_doi(client, &doi, creds);
    }
    if let Some(arxiv) = detect_arxiv_id(q) {
        return lookup_by_arxiv(client, &arxiv, creds);
    }
    lookup_by_title(client, q, creds)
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

/// 按 DOI 依次查询 Crossref、OpenAlex（带 polite pool 邮箱/Key）与 Semantic Scholar（带 x-api-key）。
fn lookup_by_doi(client: &dyn EnrichHttpClient, doi: &str, creds: &EnrichCredentials) -> Result<EnrichedMetadata, String> {
    let enc = percent_encode(doi);
    if let Ok((200, body)) = client.get_text(&format!("https://api.crossref.org/works/{enc}"), &[])
        && let Ok(val) = serde_json::from_str::<Value>(&body) && let Some(msg) = val.get("message")
    {
        return Ok(from_work(normalize_crossref_work(msg), "Crossref"));
    }
    let oa_url = creds.append_openalex_params(&format!("https://api.openalex.org/works/https://doi.org/{enc}"));
    if let Ok((200, body)) = client.get_text(&oa_url, &[]) && let Ok(val) = serde_json::from_str::<Value>(&body) {
        return Ok(from_work(normalize_openalex_work(&val), "OpenAlex"));
    }
    let s2 = format!("https://api.semanticscholar.org/graph/v1/paper/DOI:{enc}?fields=title,authors,year,venue,abstract,externalIds,citationCount,url");
    if let Ok((200, body)) = client.get_text(&s2, &creds.s2_headers()) && let Ok(val) = serde_json::from_str::<Value>(&body) {
        return Ok(from_work(normalize_s2_work(&val), "Semantic Scholar"));
    }
    Err(format!("未能从 Crossref / OpenAlex / Semantic Scholar 检索到 DOI：{doi}"))
}

/// 按 arXiv 编号查询 Semantic Scholar 与 OpenAlex。
fn lookup_by_arxiv(client: &dyn EnrichHttpClient, arxiv: &str, creds: &EnrichCredentials) -> Result<EnrichedMetadata, String> {
    let enc = percent_encode(arxiv);
    let s2 = format!("https://api.semanticscholar.org/graph/v1/paper/ARXIV:{enc}?fields=title,authors,year,venue,abstract,externalIds,citationCount,url");
    if let Ok((200, body)) = client.get_text(&s2, &creds.s2_headers())
        && let Ok(val) = serde_json::from_str::<Value>(&body)
        && val.get("title").and_then(Value::as_str).is_some_and(|t| !t.is_empty())
    {
        return Ok(from_work(normalize_s2_work(&val), "Semantic Scholar (arXiv)"));
    }
    let oa = creds.append_openalex_params(&format!("https://api.openalex.org/works?search={enc}&per-page=1"));
    if let Ok((200, body)) = client.get_text(&oa, &[])
        && let Ok(val) = serde_json::from_str::<Value>(&body) && let Some(first) = val.pointer("/results/0")
    {
        return Ok(from_work(normalize_openalex_work(first), "OpenAlex (arXiv)"));
    }
    Err(format!("未找到 arXiv 文献：{arxiv}"))
}

/// 按标题依次查询 Crossref 与 OpenAlex。
fn lookup_by_title(client: &dyn EnrichHttpClient, title: &str, creds: &EnrichCredentials) -> Result<EnrichedMetadata, String> {
    let enc = percent_encode(title);
    let cr = format!("https://api.crossref.org/works?query.title={enc}&rows=1");
    if let Ok((200, body)) = client.get_text(&cr, &[])
        && let Ok(val) = serde_json::from_str::<Value>(&body) && let Some(first) = val.pointer("/message/items/0")
    {
        return Ok(from_work(normalize_crossref_work(first), "Crossref"));
    }
    let oa = creds.append_openalex_params(&format!("https://api.openalex.org/works?search={enc}&per-page=1"));
    if let Ok((200, body)) = client.get_text(&oa, &[])
        && let Ok(val) = serde_json::from_str::<Value>(&body) && let Some(first) = val.pointer("/results/0")
    {
        return Ok(from_work(normalize_openalex_work(first), "OpenAlex"));
    }
    Err(format!("按标题检索未命中：{title}"))
}

/// 将 `ResearchWork` 映射为 `EnrichedMetadata`。
fn from_work(w: ResearchWork, source: &str) -> EnrichedMetadata {
    EnrichedMetadata {
        title: w.title, authors: w.authors.into_iter().map(|a| a.name).collect(),
        year: w.year.map(i64::from), venue: w.source_name, doi: w.doi,
        abstract_text: if w.abstract_text.is_empty() { w.snippet } else { w.abstract_text },
        url: w.page_url, citations: (w.cited_by > 0).then_some(w.cited_by), source: source.to_owned(),
    }
}

fn detect_doi(raw: &str) -> Option<String> {
    let cleaned = litboard_bridge::clean_doi(raw);
    cleaned.starts_with("10.").then_some(cleaned)
}

fn detect_arxiv_id(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("arxiv:") {
        let id = rest.trim();
        return (!id.is_empty()).then(|| id.to_owned());
    }
    let s = raw.trim();
    let (left, right) = s.split_once('.')?;
    if left.len() == 4 && left.bytes().all(|b| b.is_ascii_digit())
        && right.len() >= 4 && right.bytes().take(4).all(|b| b.is_ascii_digit())
    {
        return Some(s.to_owned());
    }
    None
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
