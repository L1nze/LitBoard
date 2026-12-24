//! 中文题录请求路由、授权集合及可继续的人工检索指引。
#![forbid(unsafe_code)]
use super::{DiscoverySource, ResearchError, encode_query, get_json_with_headers, pubscholar, records, utils, wanfang};
use crate::models::ResearchWork;
use crate::discovery_live::{SourceCoverage, coverage::{FetchedSource, count}};
use super::page::{self, ChineseIssue, issue};
use litboard_net::{CancelToken, HttpClient, HttpRequest, NetError};
use serde_json::{Value, json};

pub(super) struct Request<'a> {
    pub http: &'a dyn HttpClient,
    pub source: DiscoverySource,
    pub base_url: &'a str,
    pub user_agent: &'a str,
    pub query: &'a str,
    pub years: Option<(i32, i32)>,
    pub limit: usize,
    pub cancel: &'a CancelToken,
    pub document_type: Option<&'a str>,
    pub wanfang_key: &'a str,
}

const WANFANG_PUBLIC: &str = "https://s.wanfangdata.com.cn/paper";
const CNKI_PUBLIC: &str = "https://kns.cnki.net/kns8s/search";
const CQVIP_PUBLIC: &str = "https://qikan.cqvip.com/Qikan/Search/Index";

/// 校验文献类别并按中文来源路由检索请求。
pub(super) fn fetch(req: Request<'_>) -> Result<FetchedSource, ResearchError> {
    req.cancel.check().map_err(|e| ResearchError::InvalidInput(e.to_string()))?;
    if !matches!(req.document_type,None|Some("journal"|"master"|"doctoral")) { return Err(ResearchError::InvalidInput("无效的中文文献类别".into())); }
    if matches!(req.document_type,Some("master"|"doctoral")) && matches!(req.source,DiscoverySource::PubScholar|DiscoverySource::Cqvip) {
        return Err(ResearchError::InvalidInput("该渠道当前为期刊题录范围；学位论文请选知网或已授权万方 OpenThesis".into()));
    }
    let base = req.base_url.trim_end_matches('/');
    if req.source == DiscoverySource::Wanfang && matches!(base,WANFANG_PUBLIC|wanfang::API_URL) {
        let key = if req.wanfang_key.trim().is_empty() { std::env::var("WFDATA_APP_KEY").unwrap_or_default() } else { req.wanfang_key.to_owned() };
        if !key.trim().is_empty() {
            let setting = std::env::var("WFDATA_COLLECTIONS").unwrap_or_default();
            return wanfang::fetch(req.http,&key,&setting,req.query,req.limit,req.document_type,req.user_agent,req.cancel);
        }
        if base == wanfang::API_URL { return Err(guidance(&req)); }
    }
    if (req.source == DiscoverySource::Cnki && base == CNKI_PUBLIC) || (req.source == DiscoverySource::Cqvip && base == CQVIP_PUBLIC) {
        return Err(guidance(&req));
    }
    fetch_public(req)
}

/// 解析公开的中文题录服务响应。
fn fetch_public(req: Request<'_>) -> Result<FetchedSource,ResearchError> {
    let official_pubscholar = req.source == DiscoverySource::PubScholar && req.base_url.trim_end_matches('/') == pubscholar::API_URL;
    let url = query_url(&req)?;
    let raw = if req.source == DiscoverySource::PubScholar {
        get_json_with_headers(req.http,&url,req.user_agent,&[],req.cancel).map_err(|err| match err {
            ResearchError::Json(_) => guidance(&req),
            other => other,
        })?
    } else {
        let body = public_body(&req, &url)?;
        let text = std::str::from_utf8(&body).map_err(|_| guidance(&req))?.trim_start_matches('\u{feff}').trim_start();
        if text.starts_with('<') { return html_response(&req, text); }
        serde_json::from_str(text).map_err(|_| guidance(&req))?
    };
    if official_pubscholar || req.source == DiscoverySource::PubScholar && raw.get("header").is_some() {
        let works = pubscholar::parse_results(&raw,req.limit.min(20))?;
        let scanned = raw["results"].as_array().map_or(works.len(), Vec::len);
        let coverage = SourceCoverage::page(scanned, count(&raw["header"]["numFound"]), None);
        return Ok(FetchedSource { works, coverage });
    }
    if requires_manual(&raw) { return Err(service_error(&raw)); }
    let rows = extract_records(&raw).ok_or_else(|| guidance(&req))?;
    let total = ["/numFound","/num_found","/total","/count","/data/total"].iter().filter_map(|p| raw.pointer(p)).find_map(count);
    if total.is_some_and(|total| total < rows.len() || total > 0 && rows.is_empty()) { return Err(guidance(&req)); }
    let works = filter_records(&req, rows)?;
    let coverage = SourceCoverage::page(rows.len(), total, raw["hasMore"].as_bool());
    Ok(FetchedSource { works, coverage })
}

/// 对公开列表按实际类型筛选，保留原始扫描范围。
fn html_response(req: &Request<'_>, text: &str) -> Result<FetchedSource,ResearchError> {
    let mut fetched = page::page(req.source, text, req.cancel)?;
    fetched.works.retain(|work| utils::matches_document_type(&work.work_type,req.document_type));
    fetched.works.truncate(req.limit);
    Ok(fetched)
}

/// 只在明确出现验证或登录标记时提示人工验证。
fn service_error(raw: &Value) -> ResearchError {
    if raw["needLogin"] == true || raw["captcha"] == true || raw["captcha"].as_str().is_some_and(|s| !s.is_empty()) {
        return issue(ChineseIssue::Verification, "请在官网人工完成登录或验证，再导入公开题录");
    }
    ResearchError::WebFetchBlocked("中文题录服务返回业务错误".into())
}

/// 公开题录请求只读取单跳响应，区分网络失败与人工操作。
fn public_body(req: &Request<'_>, url: &str) -> Result<Vec<u8>,ResearchError> {
    let mut request = HttpRequest::get(url);
    request.headers.insert("User-Agent".into(), req.user_agent.into());
    request.headers.insert("Accept".into(), "application/json, text/html".into());
    let response = req.http.send_once(&request, req.cancel).map_err(|err| match err {
        NetError::Timeout(_) => issue(ChineseIssue::Timeout, "中文来源检索超时"),
        NetError::HttpStatus { status, .. } => public_error(status),
        _ => ResearchError::WebFetchBlocked("中文来源连接失败或被安全策略拦截".into()),
    })?;
    if !response.is_success() { return Err(public_error(response.status)); }
    Ok(response.body)
}

/// 不把拒绝访问、限流或服务故障推断为验证码。
fn public_error(status: u16) -> ResearchError {
    ResearchError::WebFetchBlocked(format!("中文来源请求失败（HTTP {status}）"))
}

/// 按来源提供的文献类别核对实际命中。
fn filter_records(req: &Request<'_>, rows: &[Value]) -> Result<Vec<ResearchWork>, ResearchError> {
    let parsed: Vec<_> = rows.iter().filter_map(|row| records::record(req.source,row)).take(req.limit).collect();
    if parsed.is_empty() && !rows.is_empty() { return Err(guidance(req)); }
    let mut works = Vec::new();
    let mut unknown = false;
    for work in parsed {
        if utils::matches_document_type(&work.work_type,req.document_type) { works.push(work); }
        else if work.work_type.is_empty() || work.work_type == "dissertation" { unknown = true; }
    }
    if works.is_empty() && unknown { return Err(guidance(req)); }
    Ok(works)
}

/// 按中文检索渠道生成查询地址。
fn query_url(req: &Request<'_>) -> Result<String,ResearchError> {
    let base = req.base_url.trim_end_matches('/');
    let encoded = encode_query(req.query);
    let limit = req.limit;
    Ok(match req.source {
        DiscoverySource::PubScholar if base == pubscholar::API_URL => pubscholar::query_url(base,req.query,limit),
        DiscoverySource::PubScholar => format!("{base}?q={encoded}&pageSize={limit}"),
        DiscoverySource::Cnki => format!("{base}?q={encoded}&size={limit}"),
        DiscoverySource::Cqvip => format!("{base}?key={encoded}&pageSize={limit}"),
        DiscoverySource::Wanfang if base == WANFANG_PUBLIC => format!("{}&rows={limit}",browser_search(req.source,req.query,req.document_type,req.years).unwrap_or_default()),
        DiscoverySource::Wanfang => format!("{base}?q={encoded}&rows={limit}"),
        _ => return Err(ResearchError::InvalidInput("非中文渠道".into())),
    })
}

/// 识别登录、验证或需人工续办的响应。
fn requires_manual(raw: &Value) -> bool {
    let code = utils::first(raw,&["code"]).to_ascii_uppercase();
    raw["captcha"] == true || raw["captcha"].as_str().is_some_and(|s| !s.is_empty()) || raw["needLogin"] == true
        || !matches!(code.as_str(),""|"0"|"200"|"OK"|"SUCCESS") || raw["success"] == false
        || !raw["error"].is_null() && raw["error"] != false && raw["error"] != ""
}

/// 从多种响应结构中找到题录列表。
fn extract_records(raw: &Value) -> Option<&[Value]> {
    if let Some(rows) = raw.as_array() { return Some(rows); }
    for ptr in ["/documents", "/data/rows", "/rows", "/data/items", "/results", "/data/records", "/data/list", "/data", "/items", "/records"] {
        if let Some(arr) = raw.pointer(ptr).and_then(Value::as_array) { return Some(arr); }
    }
    None
}

/// 只为万方普通关键词补充完整、有效的年份范围。
fn browser_query(source: DiscoverySource, query: &str, years: Option<(i32, i32)>) -> String {
    let term = query.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some((from, to)) = years else { return term };
    if source != DiscoverySource::Wanfang || !(1001..=9999).contains(&from) || !(from..=9999).contains(&to)
        || term.is_empty() || !term.chars().all(|c| c.is_alphanumeric() || c == ' ')
        || term.split(' ').any(|word| matches!(word.to_ascii_uppercase().as_str(), "AND" | "OR" | "NOT"))
    {
        return term;
    }
    format!("({term}) Date:{from}-{to}")
}

/// 生成带原检索词、年份和类别的官方地址。
pub(super) fn browser_search(source: DiscoverySource, query: &str, requested: Option<&str>, years: Option<(i32,i32)>) -> Option<String> {
    let encoded = encode_query(&browser_query(source, query, years));
    match source {
        DiscoverySource::PubScholar => Some("https://pubscholar.cn/".into()),
        DiscoverySource::Cnki => Some(format!("{CNKI_PUBLIC}?classid=WD0FTY92&korder=SU&language=CHS&uniplatform=NZKPT&kw={encoded}")),
        DiscoverySource::Cqvip => Some("https://qikan.cqvip.com/".into()),
        DiscoverySource::Wanfang => {
            let mut url = format!("{WANFANG_PUBLIC}?q={encoded}");
            let choice = match requested { Some("journal") => Some(("期刊论文","Periodical")), Some("master"|"doctoral") => Some(("学位论文","Thesis")), _=>None };
            if let Some((label,value)) = choice { url.push_str(&format!("&facet={}",encode_query(&json!([{"Type":{"label":[label],"title":"资源类型","value":[value]}}]).to_string()))); }
            Some(url)
        }
        _ => None,
    }
}

/// 生成对应来源的官方人工检索和导入指引。
fn guidance(req: &Request<'_>) -> ResearchError {
    let url = browser_search(req.source,req.query,req.document_type,req.years).unwrap_or_default();
    let category = match req.document_type { Some("master")=>"硕士论文",Some("doctoral")=>"博士论文",Some("journal")=>"期刊论文",_=>"所需文献" };
    let action = match req.source {
        DiscoverySource::Cnki => "在知网总库结果页选择相应文献类别",
        DiscoverySource::Wanfang => "在万方页面核对资源类型及硕士/博士学位；如订阅官方接口，可配置 WFDATA_APP_KEY 和 WFDATA_COLLECTIONS",
        DiscoverySource::Cqvip => "在维普首页输入检索词并选择期刊题录",
        DiscoverySource::PubScholar => "在 PubScholar 首页输入检索词",
        _=>"在官网检索",
    };
    issue(ChineseIssue::Manual, format!("{} 需要浏览器操作或未返回可识别题录。请打开 {url}，检索「{}」的{category}，{action}。遇登录、验证码或订阅限制请人工处理；之后从详情页复制 DOI/题录链接，或导出题录后导入 LitBoard。",req.source.as_str(),req.query))
}
