//! 多源并发入口以 URL 路由的注入桩验证默认来源和部分失败。
use super::*;
use litboard_net::{HttpRequest,NetError,SseStream};
use std::collections::HashMap;

#[derive(Default)]
struct Routes{replies:HashMap<&'static str,HttpResponse>,recorded:Mutex<Vec<HttpRequest>>}
impl Routes{
    /// 为指定检索端点登记模拟响应。
    fn add(&mut self,url:&'static str,value:HttpResponse){self.replies.insert(url,value);}
    /// 为模拟检索端点登记原始文本成功响应。
    fn raw(&mut self,url:&'static str,body:&str){self.add(url,HttpResponse{status:200,headers:Default::default(),body:body.as_bytes().to_vec()});}
    /// 返回模拟传输已记录的请求列表。
    fn calls(&self)->Vec<HttpRequest>{self.recorded.lock().unwrap().clone()}
}
impl HttpClient for Routes{
    /// 按请求端点返回模拟响应并记录请求。
    fn send(&self,req:&HttpRequest,cancel:&CancelToken)->Result<HttpResponse,NetError>{
        cancel.check()?;self.recorded.lock().unwrap().push(req.clone());
        self.replies.get(req.url.split('?').next().unwrap()).cloned().ok_or_else(||NetError::Transport("unexpected mock URL".into()))
    }
    /// 将单跳请求交由同一模拟路由处理。
    fn send_once(&self,req:&HttpRequest,cancel:&CancelToken)->Result<HttpResponse,NetError>{self.send(req,cancel)}
    /// 禁止多源检索测试发起流式请求。
    fn send_stream(&self,_:&HttpRequest,_:&CancelToken)->Result<SseStream,NetError>{panic!("unexpected streaming")}
}

/// 验证默认四源检索合并重复题录并在部分失败时落库。
#[test]
fn multi_default_four_sources_merge_and_persist_despite_one_failure(){
    let mut routes=Routes::default();
    routes.raw(ARXIV,"<feed><entry><id>https://arxiv.org/abs/2401.12345v1</id><title>Shared synthetic study</title><doi>10.1000/shared</doi><published>2024-01-02</published><summary>arXiv abstract</summary></entry></feed>");
    routes.add("https://api.crossref.org/works",response(200,json!({"message":{"items":[{"DOI":"10.1000/shared","title":["Shared synthetic study"],"abstract":"Longer Crossref abstract","published":{"date-parts":[[2024,1,2]]}}]}})));
    routes.add("https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esearch.fcgi",response(200,json!({"esearchresult":{"count":"1","idlist":["12345"]}})));
    routes.raw("https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi","<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>12345</PMID><Article><ArticleTitle>Distinct clinical publication</ArticleTitle><ArticleDate><Year>2024</Year><Month>01</Month><Day>03</Day></ArticleDate></Article></MedlineCitation></PubmedArticle></PubmedArticleSet>");
    routes.add(PREPRINTS,response(503,json!({})));
    let routes=Arc::new(routes);let h=Harness::new(discovery(routes.clone(),false),routes.clone());
    let result=h.call("search_multi",json!({"query":"synthetic study"})).unwrap();
    assert_eq!(result["ok"],true);assert_eq!(result["count"],2);assert_eq!(result["retrySources"],json!(["preprints"]));
    let rows=h.persisted(&result);assert_eq!(rows.len(),2);assert_eq!(h.count(),2);
    assert_eq!(result["works"][0]["foundIn"],json!(["arxiv","crossref"]));
    assert!(rows.iter().any(|w|w.doi=="10.1000/shared"));assert!(rows.iter().any(|w|w.extra_ids.iter().any(|e|e.kind=="pmid" && e.value=="12345")));
    let calls=routes.calls();assert_eq!(calls.len(),5);
    assert_eq!(result["sources"].as_array().unwrap().iter().map(|s|s["source"].as_str().unwrap()).collect::<Vec<_>>(),vec!["arxiv","crossref","pubmed","preprints"]);
    assert!(calls.iter().all(|r|!r.url.contains("openalex") && !r.url.contains("semanticscholar")));
}

/// 验证指定 S2 来源近期筛选及非法源不联网。
#[test]
fn multi_explicit_semantic_scholar_respects_recent_days_and_invalid_source_is_offline(){
    let (h,http)=Harness::mock(false);
    let (_,now)=litboard_agent::session_types::utc_date_and_iso_now();let today=&now[..10];
    push(&http,json!({"data":[{"paperId":"old","title":"Old publication","publicationDate":"1999-01-01"},{"paperId":"new","title":"Recent publication","publicationDate":today,"abstract":"Actual abstract","externalIds":{"DOI":"10.1000/recent"}}]}));
    let out=h.call("search_multi",json!({"query":"recent papers","sources":"semantic_scholar,semantic_scholar","days":7,"limit":1})).unwrap();
    assert_eq!(out["count"],1);let work=h.persisted(&out).remove(0);assert_eq!(work.doi,"10.1000/recent");assert_eq!(work.pubdate,today);
    let requests=http.recorded_requests();assert_eq!(requests.len(),1);
    assert!(requests[0].url.contains("api.semanticscholar.org/graph/v1/paper/search"));assert!(requests[0].url.contains("limit=5"));
    assert!(h.call("search_multi",json!({"query":"q","sources":"arxiv,unsupported"})).is_err());
    assert!(h.call("search_multi",json!({"query":"q","days":-1})).is_err());assert_eq!(http.recorded_requests().len(),1);
    assert_eq!(h.count(),1);
}
