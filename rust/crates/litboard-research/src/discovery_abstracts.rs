//! 统一的缺摘要 DOI 级联，凭据封装在已有调研客户端内。

#[path = "discovery_abstract_elsevier.rs"]
pub mod elsevier;

use super::LiveDiscoveryClient;
use crate::normalize::{abstract_from_inverted_index, normalize_doi, strip_jats_html};
use litboard_net::{CancelToken, HttpRequest, NetError};
use serde_json::Value;
use std::{collections::HashMap, time::{Duration, Instant}};

const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_ABSTRACT: usize = 100_000;

/// 已核验身份的摘要及真实来源。
pub struct FetchedAbstract {
    /// 摘要文本。
    pub text: String,
    /// 对应数据库摘要来源名称。
    pub source: &'static str,
}

/// 单源尝试的无敏感信息状态。
#[derive(serde::Serialize)]
pub struct AbstractAttempt {
    /// 尝试的数据源。
    pub source: &'static str,
    /// 稳定的状态码，不含上游响应正文。
    pub status: &'static str,
}

/// 单个 DOI 的级联结果及部分失败回执。
#[derive(Default)]
pub struct AbstractFetchReport {
    /// 首个成功的完整摘要。
    pub found: Option<FetchedAbstract>,
    /// 实际尝试的来源和状态。
    pub attempts: Vec<AbstractAttempt>,
    /// 某一来源明确限流，调用方可暂停后续批量请求。
    pub rate_limited: bool,
    /// 用户撤销请求。
    pub cancelled: bool,
    /// 达到本批总时限。
    pub timed_out: bool,
}

impl LiveDiscoveryClient {
    /// 按已配置的来源依次补查选定 DOI 的摘要。
    pub fn fetch_missing_abstract(&self, doi: &str, email: &str, cancel: &CancelToken, deadline: Instant) -> AbstractFetchReport {
        self.fetch_abstract_sources(doi, email, cancel, deadline, true)
    }

    /// 自动扫描仅查询通用元数据渠道。
    pub fn fetch_open_abstract(&self, doi: &str, cancel: &CancelToken, deadline: Instant) -> AbstractFetchReport {
        self.fetch_abstract_sources(doi, "", cancel, deadline, false)
    }

    /// 复用回填优先级、身份校验和限时基础设施。
    fn fetch_abstract_sources(&self, doi: &str, email: &str, cancel: &CancelToken, deadline: Instant, elsevier: bool) -> AbstractFetchReport {
        let mut report = AbstractFetchReport::default();
        if !self.valid_abstract_doi(doi, email) {
            report.attempts.push(AbstractAttempt {source:"input",status:"invalid_doi"});
            return report;
        }
        for source in ["crossref","openalex","elsevier"] {
            if cancel.is_cancelled() || Instant::now() >= deadline { break; }
            if source == "elsevier" && (!elsevier || self.scopus_api_key.trim().is_empty()) { continue; }
            let result = self.abstract_from_source(source, doi, email, cancel, deadline);
            if report.record(source, result) { break; }
        }
        report.cancelled = cancel.is_cancelled();
        report.timed_out = Instant::now() >= deadline && report.found.is_none();
        report
    }

    /// 校验摘要请求 DOI 的格式、长度及凭据隔离。
    fn valid_abstract_doi(&self, doi: &str, email: &str) -> bool {
        !doi.is_empty() && normalize_doi(doi) == doi && doi.len() <= 512 && !doi.chars().any(char::is_control)
            && [&self.openalex_key, &self.scopus_api_key].iter().all(|key| key.is_empty() || !doi.contains(key.as_str()))
            && (email.trim().is_empty() || !doi.contains(email.trim()))
    }

    /// 按来源获取摘要并脱敏检查内容大小。
    fn abstract_from_source(&self, source: &str, doi: &str, email: &str, cancel: &CancelToken, deadline: Instant) -> Result<String, &'static str> {
        let mut text = match source {
            "crossref" => self.crossref_abstract(doi,email,cancel,deadline)?,
            "openalex" => self.openalex_abstract(doi,email,cancel,deadline)?,
            "elsevier" => elsevier::fetch(self.http.as_ref(),self.scopus_api_key.trim(),doi,cancel,deadline)?.abstract_text,
            _ => return Err("invalid_source"),
        };
        for secret in [self.openalex_key.as_str(), self.scopus_api_key.as_str(), email.trim()] {
            text = elsevier::redact(text, secret);
        }
        if text.trim().is_empty() { return Err("no_abstract"); }
        if text.len() > MAX_ABSTRACT { return Err("abstract_too_large"); }
        Ok(text)
    }

    /// 按 DOI 请求 Crossref 并核验及清洗摘要。
    fn crossref_abstract(&self, doi: &str, email: &str, cancel: &CancelToken, deadline: Instant) -> Result<String, &'static str> {
        let url = format!("{}/works/{}", self.crossref_base, elsevier::encode_segment(doi));
        let url = append_email(url, &self.crossref_base, "https://api.crossref.org", email);
        let data = self.abstract_json(&url, cancel, deadline)?;
        let message = data.get("message").ok_or("invalid_response")?;
        if message.get("DOI").and_then(Value::as_str).map(normalize_doi).as_deref() != Some(doi) { return Err("doi_mismatch"); }
        Ok(strip_jats_html(message.get("abstract").and_then(Value::as_str).unwrap_or("")))
    }

    /// 核验 OpenAlex 的 DOI 并从倒排索引还原摘要。
    fn openalex_abstract(&self, doi: &str, email: &str, cancel: &CancelToken, deadline: Instant) -> Result<String, &'static str> {
        let mut url = format!("{}/works/https://doi.org/{}", self.openalex_base, elsevier::encode_segment(doi));
        url = append_email(url,&self.openalex_base,"https://api.openalex.org",email);
        if self.openalex_base == "https://api.openalex.org" && !self.openalex_key.trim().is_empty() {
            let separator = if url.contains('?') {'&'} else {'?'};
            url.push_str(&format!("{separator}api_key={}",elsevier::encode_segment(&self.openalex_key)));
        }
        let data = self.abstract_json(&url,cancel,deadline)?;
        let returned = data.get("doi").and_then(Value::as_str).or_else(||data.pointer("/ids/doi").and_then(Value::as_str));
        if returned.map(normalize_doi).as_deref() != Some(doi) { return Err("doi_mismatch"); }
        let Some(index) = data.get("abstract_inverted_index").filter(|value| !value.is_null()) else { return Ok(String::new()); };
        let index: HashMap<String,Vec<usize>> = serde_json::from_value(index.clone()).map_err(|_|"invalid_response")?;
        Ok(abstract_from_inverted_index(&index))
    }

    /// 限时单跳获取 JSON 摘要响应并检查大小。
    fn abstract_json(&self, url: &str, cancel: &CancelToken, deadline: Instant) -> Result<Value, &'static str> {
        if cancel.is_cancelled() { return Err("cancelled"); }
        let remaining = deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(15));
        if remaining.is_zero() { return Err("timeout"); }
        let mut request = HttpRequest::get(url);
        request.headers.insert("Accept".into(),"application/json".into());
        request.headers.insert("User-Agent".into(),self.user_agent.clone());
        request.timeout_ms = remaining.as_millis().max(1) as u64;
        let response = self.http.send_once(&request,cancel).map_err(net_failure)?;
        if !response.is_success() { return Err(http_status(response.status)); }
        if response.body.len() > MAX_RESPONSE { return Err("response_too_large"); }
        serde_json::from_slice(&response.body).map_err(|_|"invalid_response")
    }
}

impl AbstractFetchReport {
    /// 记录各摘要来源的尝试状态及首个成功结果。
    fn record(&mut self, source: &'static str, result: Result<String, &'static str>) -> bool {
        let status = match result {
            Ok(text) => { self.found = Some(FetchedAbstract {text,source}); "found" }
            Err(status) => status,
        };
        self.rate_limited |= status == "rate_limited";
        self.attempts.push(AbstractAttempt {source,status});
        self.found.is_some()
    }
}

/// 仅向对应官方摘要接口附加联系邮箱。
fn append_email(mut url: String, base: &str, official: &str, email: &str) -> String {
    if base == official && !email.trim().is_empty() {
        url.push_str(&format!("?mailto={}",elsevier::encode_segment(email.trim())));
    }
    url
}

/// 将摘要请求 HTTP 状态映射为稳定错误码。
fn http_status(status: u16) -> &'static str {
    match status {
        300..=399 => "redirect_refused", 401|403 => "unauthorized", 404 => "not_found", 429 => "rate_limited",
        500..=599 => "service_unavailable", _ => "http_error",
    }
}

/// 将摘要网络故障转换为脱敏状态码。
fn net_failure(error: NetError) -> &'static str {
    match error {
        NetError::HttpStatus {status,..} => http_status(status), NetError::QuotaBlocked {..} => "rate_limited",
        NetError::Cancelled => "cancelled", NetError::Timeout(_) => "timeout", NetError::BodyTooLarge {..} => "response_too_large",
        NetError::TooManyRedirects(_) => "redirect_refused", _ => "transport_failed",
    }
}
