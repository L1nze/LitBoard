//! PDF 专用查询只发送 DOI、已识别的题名或 ISSN；所有回退共用一个截止时间。

use crate::live_enrich::{EnrichCredentials, EnrichHttpClient, EnrichedMetadata};
use crate::live_enrich_http::{lookup_by_arxiv, lookup_by_doi, lookup_by_title_matching};
use crate::live_update::guarded_http;
use litboard_model::normalize_doi;
use serde_json::Value;
use std::io::Read;
use std::time::{Duration, Instant};

pub(super) const BUDGET: Duration = Duration::from_secs(8);

/// 不接受文件、正文、凭据或完整文献对象。
#[derive(Clone, Debug, Default)]
pub(super) struct Query {
    pub(super) doi: String,
    pub(super) arxiv: String,
    pub(super) title: String,
    pub(super) issn: String,
}

/// 规范化现代 arXiv 编号并拒绝非法版本号或字符。
fn clean_arxiv(value: &str) -> String {
    let lower = value.trim().to_ascii_lowercase();
    let s = lower.strip_prefix("arxiv:").unwrap_or(&lower).trim().trim_end_matches('.');
    let base = match s.split_once('v') {
        Some((b, v)) if !v.is_empty() && v.bytes().all(|x| x.is_ascii_digit()) => b,
        Some(_) => return String::new(),
        None => s,
    };
    let Some((yymm, seq)) = base.split_once('.') else { return String::new(); };
    if yymm.len() == 4 && (4..=5).contains(&seq.len()) && yymm.bytes().chain(seq.bytes()).all(|b| b.is_ascii_digit()) {
        base.to_owned()
    } else { String::new() }
}

/// 发行标识不含任意后缀、分隔符或文件路径。
fn issn_key(value: &str) -> String {
    let code: String = value.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if code.len() != 8 || !code.as_bytes()[..7].iter().all(u8::is_ascii_digit)
        || !matches!(code.as_bytes()[7], b'0'..=b'9' | b'X' | b'x') { return String::new(); }
    format!("{}-{}", &code[..4], code[4..].to_ascii_uppercase())
}

/// 过滤可疑路径、邮件地址及正文片段。
fn safe_title(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    (4..=350).contains(&s.chars().count()) && !s.contains(['\\', '@'])
        && !s.starts_with('/') && !s.contains(":/") && !s.chars().any(char::is_control)
        && ![".pdf", "file:", "abstract:", "摘要：", "keywords:", "关键词："].iter().any(|v| lower.contains(v))
}

/// 校验本地抽取的检索字段，不用文件名代替题名。
impl Query {
    /// 规范化并校验 PDF 自动题录查询的检索字段。
    pub(super) fn new(doi: &str, title: &str, issn: &str) -> Self {
        Self::new_with_arxiv(doi, "", title, issn)
    }

    /// 规范化并校验包含 arXiv 编号在内的检索字段。
    pub(super) fn new_with_arxiv(doi: &str, arxiv: &str, title: &str, issn: &str) -> Self {
        let mut doi = normalize_doi(doi);
        let valid = doi.strip_prefix("10.").and_then(|v| v.split_once('/')).is_some_and(|(n, suffix)| {
            (4..=9).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) && !suffix.is_empty()
                && suffix.is_ascii() && !suffix.contains(['\\', '@', '?', '#']) && !suffix.contains(":/")
                && !suffix.chars().any(|c| c.is_whitespace() || c.is_control())
        });
        if !valid || doi.len() > 255 { doi.clear(); }
        let title = if safe_title(title) { title.trim().to_owned() } else { String::new() };
        Self { doi, arxiv: clean_arxiv(arxiv), title, issn: issn_key(issn) }
    }

    /// 依次查 DOI、arXiv、题名和期刊，超时丢弃结果。
    pub(super) fn lookup(&self, http: &dyn EnrichHttpClient, end: Instant) -> Option<(EnrichedMetadata, bool)> {
        let anonymous = EnrichCredentials::default();
        let mut meta = None;
        if !self.doi.is_empty() && Instant::now() < end {
            meta = lookup_by_doi(http, &self.doi, &anonymous).ok().filter(|m| self.accepts(m, true));
        }
        let mut exact = meta.as_ref().is_some_and(|m| self.doi.eq_ignore_ascii_case(&normalize_doi(&m.doi)));
        if meta.is_none() && !self.arxiv.is_empty() && Instant::now() < end
            && let Ok(found) = lookup_by_arxiv(http, &self.arxiv, &anonymous)
            && self.accepts(&found, false)
        {
            exact = true;
            meta = Some(found);
        }
        if meta.is_none() && !self.title.is_empty() && Instant::now() < end {
            meta = lookup_by_title_matching(http, &self.title, &anonymous, |m| self.accepts(m, false)).ok();
        }
        if !self.issn.is_empty() && meta.as_ref().is_none_or(|m| m.venue.is_empty())
            && Instant::now() < end && let Some(venue) = lookup_venue(http, &self.issn)
        {
            meta.get_or_insert_with(EnrichedMetadata::default).venue = venue;
        }
        meta.filter(|_| Instant::now() < end).map(|m| (m, exact))
    }

    /// 拒绝冲突 DOI 或不相关的题名匹配。
    fn accepts(&self, meta: &EnrichedMetadata, by_doi: bool) -> bool {
        let remote = normalize_doi(&meta.doi);
        if !self.doi.is_empty() && !remote.is_empty() && !self.doi.eq_ignore_ascii_case(&remote) {
            return false;
        }
        !by_doi || (!remote.is_empty() && (!meta.title.is_empty() || !meta.authors.is_empty()
            || meta.year.is_some() || !meta.venue.is_empty()))
    }
}

/// 按 ISSN 匹配期刊，优先使用中文别名。
fn lookup_venue(client: &dyn EnrichHttpClient, issn: &str) -> Option<String> {
    let url = format!("https://api.openalex.org/sources?filter=issn:{issn}&per-page=5");
    let (200, body) = client.get_text(&url, &[]).ok()? else { return None };
    let data: Value = serde_json::from_str(&body).ok()?;
    data["results"].as_array()?.iter().find_map(|source| {
        let chinese = source["alternate_titles"].as_array().into_iter().flatten()
            .filter_map(Value::as_str).find(|s| s.chars().any(|c| ('一'..='鿿').contains(&c)));
        chinese.or_else(|| source["display_name"].as_str()).map(str::trim)
            .filter(|s| !s.is_empty()).map(str::to_owned)
    })
}

/// 生产请求只走固定 HTTPS 学术端点。
pub(super) struct TimedHttp<'a> {
    pub(super) end: Instant,
    pub(super) transport: Option<&'a dyn EnrichHttpClient>,
}

impl EnrichHttpClient for TimedHttp<'_> {
    /// 每个请求只使用剩余预算，禁止重定向。
    fn get_text(&self, url: &str, headers: &[(&str, &str)]) -> Result<(u16, String), String> {
        let site = guarded_http::target(url, false)?;
        if !headers.is_empty() || !matches!(site.host.as_str(), "api.crossref.org" | "api.openalex.org" | "api.semanticscholar.org") {
            return Err("拒绝非题录查询".into());
        }
        let remaining = self.end.saturating_duration_since(Instant::now());
        if remaining.is_zero() { return Err("题录查询超时".into()); }
        if let Some(mock) = self.transport { return mock.get_text(url, &[]); }
        let secs = remaining.as_secs().max(1);
        let req = litboard_net::builtin_request("GET", url, secs)?;
        let res = req.timeout(remaining).call();
        let response = match res {
            Ok(r) => r,
            Err(ureq::Error::Transport(_)) if litboard_net::builtin_uses_proxy(url) => {
                let left = self.end.saturating_duration_since(Instant::now());
                if left.is_zero() { return Err("题录查询超时".into()); }
                litboard_net::builtin_request_direct("GET", url, left.as_secs().max(1))?
                    .timeout(left).call().map_err(|_| "未取得题录")?
            }
            Err(_) => return Err("未取得题录".into()),
        };
        let mut body = String::new();
        response.into_reader().take(2_097_153).read_to_string(&mut body).map_err(|_| "题录读取失败")?;
        if body.len() > 2_097_152 { return Err("题录响应过大".into()); }
        Ok((200, body))
    }

    /// 自动补全没有上传入口。
    fn post_text(&self, _: &str, _: &[(&str, &str)], _: &[u8]) -> Result<(u16, String), String> {
        Err("题录查询不允许上传".into())
    }
}
