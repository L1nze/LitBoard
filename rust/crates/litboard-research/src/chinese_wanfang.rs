//! 万方订阅检索的固定官方端点、授权资源库及题录转换。
use super::utils;
use crate::discovery::{DiscoverySource, normalize_chinese_work};
use crate::discovery_cn::encode_query;
use crate::error::ResearchError;
use crate::discovery_live::{SourceCoverage, coverage::{FetchedSource, count}};
use crate::models::ResearchWork;
use litboard_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, NetError};
use serde_json::{Value, json};

pub(super) const API_URL: &str = "https://api.wfdata.com/openwanfang/getQuery";
pub(super) const SUBSCRIPTIONS: &str = "https://ai.wfdata.com/subscriptions";
const COLLECTIONS: [(&str,&str);3] = [("OpenPeriodicalChi","Periodical"),("OpenThesis","Thesis"),("OpenConference","Conference")];

/// 默认仅访问中文期刊订阅；其他资源库必须出现在用户配置白名单内。
fn collections(setting: &str, requested: Option<&str>) -> Result<Vec<&'static str>, ResearchError> {
    let setting = if setting.trim().is_empty() { "OpenPeriodicalChi" } else { setting };
    let mut out = Vec::new();
    for name in setting.split(',').map(str::trim) {
        let Some((collection, kind)) = COLLECTIONS.iter().find(|(c,_)| *c == name) else {
            return Err(ResearchError::InvalidInput("WFDATA_COLLECTIONS 仅接受已订阅的 OpenPeriodicalChi、OpenThesis、OpenConference".into()));
        };
        let compatible = match requested { Some("journal") => *kind == "Periodical", Some("master"|"doctoral") => *kind == "Thesis", _ => true };
        if compatible && !out.contains(collection) { out.push(*collection); }
    }
    if out.is_empty() { return Err(ResearchError::InvalidInput(format!("万方所选文献类别未配置对应授权集合，请在 {SUBSCRIPTIONS} 核对订阅，并设置 WFDATA_COLLECTIONS"))); }
    Ok(out)
}

/// 仅向固定万方端点提交授权检索。
#[allow(clippy::too_many_arguments)]
pub(super) fn fetch(http: &dyn HttpClient, key: &str, setting: &str, query: &str, limit: usize, requested: Option<&str>, agent: &str, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
    if key.trim().is_empty() { return Err(auth_error()); }
    let selected = collections(setting,requested)?;
    let rows = limit.clamp(1,50);
    let body = json!({"collections":selected,"query":query,"rows":rows});
    let mut request = HttpRequest::post_json(API_URL,body.to_string());
    request.headers.insert("User-Agent".into(),agent.into());
    request.headers.insert("Accept".into(),"application/json".into());
    request.headers.insert("X-App-Key".into(),key.trim().into());
    let response = http.send_once(&request,cancel).map_err(safe_error)?;
    parse_response(&response,&selected,rows,requested)
}

/// 构造万方订阅授权失败提示。
fn auth_error() -> ResearchError { ResearchError::WebFetchBlocked(format!("万方检索未获授权，请在 {SUBSCRIPTIONS} 核对订阅权限和 WFDATA_APP_KEY")) }
/// 构造万方检索响应结构错误。
fn invalid() -> ResearchError { ResearchError::InvalidInput("万方检索返回结构异常".into()) }
/// 按 HTTP 状态区分万方授权与请求失败。
fn status_error(status: u16) -> ResearchError {
    if matches!(status,401|403) { auth_error() }
    else { ResearchError::WebFetchBlocked(format!("万方检索请求失败（HTTP {status}）")) }
}
/// 将万方网络故障转换为脱敏提示。
fn safe_error(err: NetError) -> ResearchError {
    match err { NetError::HttpStatus { status, .. } => status_error(status),
        NetError::Cancelled => ResearchError::InvalidInput("万方检索已取消".into()),
        NetError::Timeout(_) => super::page::issue(super::page::ChineseIssue::Timeout, "万方检索超时"),
        _ => ResearchError::WebFetchBlocked("万方检索连接失败、超时或被安全策略拦截".into()) }
}

/// 校验业务状态、数量及每条记录的授权类型。
fn parse_response(response: &HttpResponse, selected: &[&str], limit: usize, requested: Option<&str>) -> Result<FetchedSource, ResearchError> {
    if !response.is_success() { return Err(status_error(response.status)); }
    let payload: Value = serde_json::from_slice(&response.body).map_err(|_| invalid())?;
    let code = utils::first(&payload,&["code"]).to_ascii_uppercase();
    if code.starts_with("APPKEY_") || matches!(code.as_str(),"401"|"403"|"UNAUTHORIZED"|"FORBIDDEN"|"PERMISSION_DENIED") { return Err(auth_error()); }
    if !matches!(code.as_str(),""|"0"|"200"|"OK"|"SUCCESS") || payload["success"] == false || !payload["error"].is_null() && payload["error"] != false && payload["error"] != "" { return Err(ResearchError::WebFetchBlocked("万方检索返回业务错误".into())); }
    let total = payload.get("numFound").or_else(|| payload.get("num_found")).and_then(count).ok_or_else(invalid)?;
    let docs = payload["documents"].as_array().ok_or_else(invalid)?;
    if total < docs.len() || total > 0 && docs.is_empty() { return Err(invalid()); }
    let mut works = Vec::new();
    let mut unknown_degree = false;
    for raw in docs.iter().take(limit) {
        let kind = resource_kind(raw);
        if !COLLECTIONS.iter().any(|(c,k)| selected.contains(c) && *k == kind) { return Err(invalid()); }
        let work = record(raw).ok_or_else(invalid)?;
        if matches!(requested,Some("master"|"doctoral")) && work.work_type == "dissertation" { unknown_degree = true; }
        if utils::matches_document_type(&work.work_type,requested) { works.push(work); }
    }
    if works.is_empty() && unknown_degree { return Err(ResearchError::InvalidInput("万方已返回学位论文，但未提供可确认的硕士/博士级别，请到官网核对学位类别".into())); }
    Ok(FetchedSource { works, coverage: SourceCoverage::page(docs.len(), Some(total), None) })
}

/// 读取万方题录的资源类别字段。
fn resource_kind(raw: &Value) -> String { utils::first(raw,&["resourceType","resource_type"]) }

/// 官方 `documents[].fields` 的标量或多值字段。
pub(super) fn record(raw: &Value) -> Option<ResearchWork> {
    let fields = raw.get("fields").filter(|v| v.is_object())?;
    let title = utils::clean(fields,&["Title"]);
    let mut id = utils::first(fields,&["Id"]);
    if id.is_empty() { id = utils::first(raw,&["id"]); }
    if title.is_empty() || id.is_empty() { return None; }
    let kind = resource_kind(raw);
    let (source, work_type) = match kind.as_str() {
        "Periodical" => ("PeriodicalTitle","article"),
        "Thesis" => ("OriginalOrganization",utils::degree_type(&utils::first(fields,&["Degree","DegreeType","DegreeName","DegreeLevel","ThesisType","AcademicDegree","Level"]))),
        "Conference" => ("MeetingTitle","proceedings-article"),
        _ => return None,
    };
    let doi = utils::doi(&utils::first(fields,&["DOI"]));
    let (mut pubdate, mut year) = utils::publication_date(&utils::first(fields,&["PublishDate"]));
    if year.is_none() { (pubdate,year) = utils::publication_date(&utils::first(fields,&["PublishYear"])); }
    let native_id = format!("{}_{}",kind.to_ascii_lowercase(),encode_query(&id));
    let lang = utils::language(&utils::first(fields,&["Language"]));
    let work = ResearchWork { title, doi:doi.clone(), pubdate, year, source_name:utils::clean(fields,&[source]), work_type:work_type.into(),
        authors:utils::authors(fields,&["Creator"]), abstract_text:utils::clean(fields,&["Abstract"]), issns:utils::field_issns(fields),
        page_url:record_url(&kind,&id,&doi), lang:if lang.is_empty() && kind == "Periodical" { "zh".into() } else { lang },
        cited_by:utils::first(fields,&["CitedCount"]).parse::<i64>().unwrap_or(0).max(0), keywords:utils::values(&fields["Keywords"]), ..Default::default() };
    let normalized = normalize_chinese_work(DiscoverySource::Wanfang,&native_id,work);
    (!normalized.extra_ids.is_empty()).then_some(normalized)
}

/// 按有效原生编号构造万方详情页或回退 DOI。
fn record_url(kind: &str, id: &str, doi: &str) -> String {
    let base = id.trim_end_matches('=');
    if !base.is_empty() && base.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') && id.len()-base.len() <= 2 {
        return format!("https://d.wanfangdata.com.cn/{}/{}",kind.to_ascii_lowercase(),encode_query(id));
    }
    doi.split_once('/').map(|(prefix,suffix)|format!("https://doi.org/{prefix}/{}",encode_query(suffix))).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use litboard_net::MockHttpClient;

    /// 构造带指定学位和编号的测试题录。
    fn thesis(degree: &str, id: &str) -> Value {
        json!({"resource_type":"Thesis","fields":{"Id":id,"Title":format!("{degree}论文"),"Degree":degree,"OriginalOrganization":"示例大学","PublishYear":2024,"Abstract":"完整摘要"}})
    }

    /// 构造指定状态码和 JSON 正文的模拟响应。
    fn response(status: u16, payload: Value) -> HttpResponse {
        HttpResponse {status,headers:Default::default(),body:payload.to_string().into_bytes()}
    }

    /// 验证学位筛选遵守订阅范围且拒绝推测学位。
    #[test]
    fn thesis_filter_never_expands_authorized_collection_or_guesses_degree() {
        let client=MockHttpClient::default();
        let cancel=CancelToken::new();
        assert!(fetch(&client,"simulated","OpenPeriodicalChi","keyword",5,Some("master"),"test",&cancel).is_err());
        assert!(client.recorded_requests().is_empty());
        client.push_response(Ok(response(200,json!({"numFound":2,"documents":[thesis("硕士","A"),thesis("博士","B")]}))));
        let rows=fetch(&client,"simulated","OpenThesis,OpenConference","keyword",5,Some("master"),"test",&cancel).unwrap().works;
        assert_eq!(rows.len(),1);assert_eq!(rows[0].work_type,"master-thesis");assert_eq!(rows[0].source_name,"示例大学");
        assert_eq!(rows[0].page_url,"https://d.wanfangdata.com.cn/thesis/A");
        let request=&client.recorded_requests()[0];
        assert_eq!(serde_json::from_slice::<Value>(request.body.as_ref().unwrap()).unwrap()["collections"],json!(["OpenThesis"]));
        client.push_response(Ok(response(200,json!({"numFound":1,"documents":[thesis("","C")]}))));
        assert!(fetch(&client,"simulated","OpenThesis","keyword",5,Some("doctoral"),"test",&cancel).unwrap_err().to_string().contains("级别"));
    }

    /// 验证原生编号及 DOI 保留且无虚构详情页。
    #[test]
    fn raw_native_identifier_and_doi_are_preserved_without_fabricated_record_url() {
        let raw=json!({"resourceType":"Periodical","fields":{"Title":"Opaque","Id":"甲/A%2F#?","DOI":"https://doi.org/10.1234%2FExample"}});
        let work=record(&raw).unwrap();
        assert_eq!(work.extra_ids[0].value,"periodical_%E7%94%B2%2FA%252F%23%3F");
        assert_eq!(work.doi,"10.1234/example");assert_eq!(work.page_url,"https://doi.org/10.1234/example");assert!(!work.is_oa);
    }

    /// 验证授权错误与数量异常均报错且隐藏敏感信息。
    #[test]
    fn authorization_errors_and_inconsistent_counts_never_look_like_zero() {
        let selected=["OpenThesis"];
        for response in [response(401,json!({"message":"simulated-secret"})),response(403,json!({"message":"simulated-secret"})),
            response(200,json!({"code":"APPKEY_INVALID","message":"simulated-secret"}))] {
            let message=parse_response(&response,&selected,5,None).unwrap_err().to_string();
            assert!(message.contains("WFDATA_APP_KEY"));assert!(!message.contains("simulated-secret"));
        }
        for payload in [json!({"numFound":1,"documents":[]}),json!({"numFound":false,"documents":[]}),
            json!({"numFound":0,"documents":[thesis("硕士","id")]}),json!({"numFound":0,"documents":[],"code":"FAILURE"})] {
            assert!(parse_response(&response(200,payload),&selected,5,None).is_err());
        }
        assert!(parse_response(&response(200,json!({"numFound":0,"documents":[]})),&selected,5,None).unwrap().works.is_empty());
    }
}
