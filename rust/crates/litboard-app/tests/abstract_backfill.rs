//! 设置页摘要回填覆盖真实候选选择、失败轮转、来源身份和取消。
use litboard_app::settings_probes::{ServiceEndpoints,backfill_research_abstracts_with_http};
use litboard_net::{CancelToken,HttpClient,HttpRequest,HttpResponse,MockHttpClient,NetError,SseStream};
use litboard_research::{ResearchDb,ResearchWork,WorkQuery,WorkTextPatch};
use serde_json::{Value,json};
use std::{collections::HashMap,path::{Path,PathBuf},sync::Arc};

const KEY:&str="SYNTHETIC_ELSEVIER_TEST_KEY";
/// 封装指定状态码和JSON正文的模拟响应。
fn response(status:u16,body:Value)->HttpResponse{HttpResponse{status,headers:HashMap::new(),body:body.to_string().into_bytes()}}
/// 构造Crossref摘要查询成功响应。
fn cr(doi:&str,text:&str)->HttpResponse{response(200,json!({"message":{"DOI":doi,"abstract":text}}))}
/// 构造Elsevier摘要查询成功响应。
fn els(doi:&str,text:&str)->HttpResponse{response(200,json!({"abstracts-retrieval-response":{"coredata":{"prism:doi":doi,"dc:description":text}}}))}
/// 构造含摘要及被引次数的合成调研文献。
fn work(id:&str,doi:&str,text:&str,cited_by:i64)->ResearchWork{
    ResearchWork{id:id.into(),doi:doi.into(),title:format!("Synthetic title {id}"),abstract_text:text.into(),cited_by,snippet:"original snippet".into(),..Default::default()}
}
/// 将合成调研文献批量写入隔离库。
fn seed(path:&Path,rows:Vec<ResearchWork>){ResearchDb::open(path).unwrap().upsert_works(&rows).unwrap();}
/// 按标识从隔离调研库读取文献。
fn get(path:&Path,id:&str)->ResearchWork{ResearchDb::open(path).unwrap().get_works(&[id.into()]).unwrap().remove(0)}

/// 验证传输和身份校验失败后由Elsevier官方接口补摘要。
#[test]
fn cascade_uses_official_elsevier_meta_abs_after_transport_and_identity_failures(){
    let temp=tempfile::tempdir().unwrap();let path=temp.path();
    seed(path,vec![work("W1","10.1000/a/b?x","",0)]);
    ResearchDb::open(path).unwrap().upsert_fulltext("W1","retained complete body").unwrap();
    let http=MockHttpClient::default();
    http.push_response(Err(NetError::Transport(KEY.into())));
    http.push_response(Ok(response(200,json!({"doi":"10.1000/wrong","abstract_inverted_index":{"WRONG":[0]}}))));
    http.push_response(Ok(els("10.1000/a/b?x","<p>Elsevier restored abstract</p>")));
    let ep=ServiceEndpoints{elsevier_base:"https://never-send.invalid".into(),url_rewrites:vec![("https://api.elsevier.com".into(),"https://never-send.invalid".into())],..Default::default()};
    let report=backfill_research_abstracts_with_http(path,"synthetic+test@example.invalid",KEY,&ep,Arc::new(http.clone()),None).unwrap();
    assert_eq!((report.scanned,report.attempted,report.updated,report.failed),(1,1,1,0));
    let requests=http.recorded_requests();assert_eq!(requests.len(),3);
    assert!(requests[0].url.contains("/works/10.1000%2Fa%2Fb%3Fx?mailto=synthetic%2Btest%40example.invalid"));
    assert!(requests[1].url.contains("/works/https://doi.org/10.1000%2Fa%2Fb%3Fx"));
    assert_eq!(requests[2].url,"https://api.elsevier.com/content/abstract/doi/10.1000%2Fa%2Fb%3Fx?view=META_ABS");
    assert_eq!(requests[2].headers.get("X-ELS-APIKey").map(String::as_str),Some(KEY));
    for request in &requests[..2]{assert!(!request.headers.contains_key("X-ELS-APIKey"));assert!(!request.url.contains(KEY));}
    let row=get(path,"W1");assert_eq!(row.abstract_text,"Elsevier restored abstract");
    assert_eq!(row.evidence_providers.abstract_provider.as_deref(),Some("elsevier"));
    assert_eq!(row.snippet,"original snippet");
    let db=ResearchDb::open(path).unwrap();
    for q in ["restored abstract","retained complete body"]{assert_eq!(db.query_works(&WorkQuery{q:q.into(),..Default::default()}).unwrap().works[0].id,"W1");}
}

/// 验证先筛缺摘要候选再限量，失败项重开后轮转。
#[test]
fn selection_filters_before_limit_and_failed_items_rotate_across_reopen(){
    let temp=tempfile::tempdir().unwrap();let path=temp.path();
    let mut rows=(0..110).map(|i|work(&format!("W{}",i+1000),&format!("10.1000/full{i}"),"Already has abstract",1000)).collect::<Vec<_>>();
    rows.extend((0..102).map(|i|work(&format!("W{}",i+1),&format!("10.1000/m{i:03}"),"",102-i)));
    rows.push(work("W9000","","",9999));seed(path,rows);
    let first=MockHttpClient::default();for _ in 0..200{first.push_response(Ok(response(404,json!({}))));}
    let report=backfill_research_abstracts_with_http(path,"","",&ServiceEndpoints::default(),Arc::new(first.clone()),None).unwrap();
    assert_eq!((report.scanned,report.attempted,report.failed),(100,100,100));
    assert_eq!(first.recorded_requests().len(),200);
    assert!(first.recorded_requests()[0].url.contains("m000"));
    let second=MockHttpClient::default();for _ in 0..200{second.push_response(Ok(response(404,json!({}))));}
    let report=backfill_research_abstracts_with_http(path,"","",&ServiceEndpoints::default(),Arc::new(second.clone()),None).unwrap();
    assert_eq!(report.scanned,100);
    assert!(second.recorded_requests()[0].url.contains("m100"));
    assert!(second.recorded_requests()[2].url.contains("m101"));
    assert_eq!(get(path,"W1000").abstract_text,"Already has abstract");
}

/// 验证限流及响应缺失身份可见且未写入摘要。
#[test]
fn rate_limit_and_missing_response_identity_are_visible_without_writes(){
    let temp=tempfile::tempdir().unwrap();let path=temp.path();
    seed(path,vec![work("W1","10.1000/a","",99),work("W2","10.1000/b","",0)]);
    let http=MockHttpClient::default();
    http.push_response(Ok(response(429,json!({"error":KEY}))));
    http.push_response(Ok(response(200,json!({"abstract_inverted_index":{"unverified":[0]}}))));
    http.push_response(Ok(response(200,json!({"abstracts-retrieval-response":{"coredata":{"dc:description":"unverified"}}}))));
    let report=backfill_research_abstracts_with_http(path,"",KEY,&ServiceEndpoints::default(),Arc::new(http.clone()),None).unwrap();
    assert!(report.rate_limited);assert_eq!((report.scanned,report.attempted,report.updated,report.failed),(2,1,0,1));
    assert_eq!(http.recorded_requests().len(),3);
    assert!(get(path,"W1").abstract_text.is_empty());assert!(get(path,"W2").abstract_text.is_empty());
}

struct Race { path:PathBuf,cancel:bool }
impl HttpClient for Race {
    /// 限制竞态模拟客户端只能发起单跳请求。
    fn send(&self,_:&HttpRequest,_:&CancelToken)->Result<HttpResponse,NetError>{panic!("must use one-hop")}
    /// 拒绝摘要回填测试中的意外流式请求。
    fn send_stream(&self,_:&HttpRequest,_:&CancelToken)->Result<SseStream,NetError>{panic!("unexpected stream")}
    /// 模拟响应前发生取消或独立连接修改摘要。
    fn send_once(&self,_:&HttpRequest,cancel:&CancelToken)->Result<HttpResponse,NetError>{
        if self.cancel {cancel.cancel();}else{
            ResearchDb::open(&self.path).unwrap().update_work_text("W1",&WorkTextPatch{title:None,abstract_text:Some("concurrent user abstract".into())},"user").unwrap();
        }
        Ok(cr("10.1000/a","stale remote abstract"))
    }
}

/// 验证并发编辑或取消时保留当前文献摘要。
#[test]
fn separate_connection_edit_and_cancellation_protect_current_row(){
    for cancelled in [false,true]{
        let temp=tempfile::tempdir().unwrap();let path=temp.path();
        seed(path,vec![work("W1","10.1000/a","",0)]);
        let report=backfill_research_abstracts_with_http(path,"","",&ServiceEndpoints::default(),Arc::new(Race{path:path.into(),cancel:cancelled}),None).unwrap();
        assert_eq!(report.updated,0);assert_eq!(report.cancelled,cancelled);
        assert_eq!(get(path,"W1").abstract_text,if cancelled{""}else{"concurrent user abstract"});
        if !cancelled {assert_eq!(report.skipped,1);}
    }
}
