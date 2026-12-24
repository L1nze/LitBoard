//! 独立 search_multi 后端的路由模拟、并发、日期、身份和限额验证。

use litboard_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, NetError, SseStream};
use litboard_research::{DiscoverySource, LiveDiscoveryClient};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, Condvar, Mutex}, time::Duration};

#[derive(Default)]
struct Routes {
    replies: HashMap<&'static str, Result<HttpResponse, NetError>>,
    requests: Mutex<Vec<HttpRequest>>,
    concurrent: usize,
    starts: Mutex<usize>,
    ready: Condvar,
    cancel_on_search: bool,
}

impl Routes {
    /// 为指定请求路由设置成功响应正文。
    fn reply(&mut self, path: &'static str, body: impl Into<Vec<u8>>) {
        self.replies.insert(path, Ok(HttpResponse {status:200,headers:HashMap::new(),body:body.into()}));
    }
    /// 为指定请求路由设置JSON成功响应。
    fn json(&mut self, path: &'static str, value: Value) { self.reply(path,value.to_string()); }
    /// 读取模拟客户端记录的全部请求。
    fn requests(&self) -> Vec<HttpRequest> { self.requests.lock().unwrap().clone() }

    /// 等待预期并发请求到齐，超时则返回错误。
    fn meet(&self) -> Result<(), NetError> {
        if self.concurrent == 0 { return Ok(()); }
        let mut starts = self.starts.lock().unwrap();
        *starts += 1;
        self.ready.notify_all();
        let (starts, _) = self.ready.wait_timeout_while(starts,Duration::from_secs(3), |count|*count < self.concurrent).unwrap();
        if *starts < self.concurrent { return Err(NetError::Timeout(3000)); }
        Ok(())
    }
}

impl HttpClient for Routes {
    /// 记录请求、等待并发并按路径返回模拟响应。
    fn send(&self, request: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        cancel.check()?;
        self.requests.lock().unwrap().push(request.clone());
        let path = request.url.split('?').next().unwrap();
        if !path.ends_with("/efetch.fcgi") { self.meet()?; }
        if self.cancel_on_search { cancel.cancel(); }
        self.replies.get(path).cloned().unwrap_or_else(|| Err(NetError::Transport("unexpected simulated route".into())))
    }
    /// 拒绝多源检索测试中的流式请求。
    fn send_stream(&self,_:&HttpRequest,_:&CancelToken)->Result<SseStream,NetError> { panic!("unexpected streaming request") }
}

const ARXIV:&str="https://arxiv.test/query";
const CROSSREF:&str="https://crossref.test/works";
const ESEARCH:&str="https://pubmed.test/esearch.fcgi";
const EFETCH:&str="https://pubmed.test/efetch.fcgi";
const PREPRINTS:&str="https://preprints.test/search";
const S2:&str="https://s2.test/paper/search";

/// 构造指向模拟学术源的多源检索客户端。
fn client(routes: Arc<Routes>) -> LiveDiscoveryClient {
    LiveDiscoveryClient::new(routes).with_service_keys("", "SYNTHETIC_S2_KEY", "SYNTHETIC_ELSEVIER_KEY")
        .with_endpoints("https://unused.test".into(),"https://crossref.test".into(),"https://s2.test".into())
        .with_feed_endpoints(ARXIV.into(),"https://pubmed.test".into(),PREPRINTS.into())
}

/// 构造arXiv文献的Atom条目。
fn atom_entry(id:usize, title:&str, doi:&str, date:&str) -> String {
    format!("<entry><id>https://arxiv.org/abs/2401.{id:05}v2</id><title>{title}</title><doi>{doi}</doi><published>{date}</published><summary>arXiv abstract</summary></entry>")
}
/// 将文献条目封装为Atom订阅源。
fn atom(entries: &[String]) -> String { format!("<feed xmlns=\"http://www.w3.org/2005/Atom\">{}</feed>",entries.join("")) }
/// 构造带DOI和出版日期的Crossref条目。
fn crossref(title:&str, doi:&str, parts:&[u64]) -> Value {
    json!({"title":[title],"DOI":doi,"type":"journal-article","published":{"date-parts":[parts]},"abstract":"Crossref abstract"})
}
/// 构造PubMed文章XML及可选月日字段。
fn pubmed_entry(id:usize,title:&str,date:&str) -> String {
    let parts:Vec<_> = date.split('-').collect();
    let month = parts.get(1).map_or(String::new(),|m|format!("<Month>{m}</Month>"));
    let day = parts.get(2).map_or(String::new(),|d|format!("<Day>{d}</Day>"));
    format!("<PubmedArticle><MedlineCitation><PMID>{id}</PMID><Article><ArticleTitle>{title}</ArticleTitle><ArticleDate><Year>{}</Year>{month}{day}</ArticleDate></Article></MedlineCitation></PubmedArticle>",parts[0])
}
/// 准备PubMed检索标识列表及详情响应。
fn pubmed(routes:&mut Routes, entries:Vec<String>) {
    let ids:Vec<_> = (1..=entries.len()).map(|id|id.to_string()).collect();
    routes.json(ESEARCH,json!({"esearchresult":{"count":ids.len().to_string(),"idlist":ids}}));
    routes.reply(EFETCH,format!("<PubmedArticleSet>{}</PubmedArticleSet>",entries.join("")));
}
/// 构造带预印本编号及日期的检索条目。
fn preprint(id:usize,title:&str,date:&str) -> Value { json!({"id":format!("PPR{id}"),"source":"PPR","title":title,"firstPublicationDate":date}) }
/// 构造含发表日期的Semantic Scholar条目。
fn s2(id:usize,title:&str,date:Value) -> Value { json!({"paperId":format!("S2{id}"),"title":title,"year":2024,"publicationDate":date,"authors":[{"name":"Synthetic author"}]}) }

/// 验证默认来源并发检索、部分失败仍保留并合并结果。
#[test]
fn default_sources_run_concurrently_and_keep_successes_after_failure() {
    let mut routes = Routes {concurrent:4,..Default::default()};
    routes.reply(ARXIV,atom(&[atom_entry(1,"Shared experiment title","10.1000/a","2024-01-02T00:00:00Z")]));
    routes.json(CROSSREF,json!({"message":{"items":[crossref("Shared experiment title","10.1000/A",&[2024,1,2])]}}));
    pubmed(&mut routes,vec![pubmed_entry(1,"Distinct medical title","2024-01-03")]);
    routes.replies.insert(PREPRINTS,Err(NetError::Timeout(5000)));
    let routes = Arc::new(routes);
    let report = client(routes.clone()).search_multi(&json!({"query":"neural beam"}),&CancelToken::new()).unwrap();
    let names:Vec<_> = report.statuses.iter().map(|s|s.source).collect();
    assert_eq!(names,[DiscoverySource::Arxiv,DiscoverySource::Crossref,DiscoverySource::Pubmed,DiscoverySource::Preprints]);
    assert_eq!(report.statuses.iter().map(|s|s.count).collect::<Vec<_>>(),vec![1,1,1,0]);
    assert!(report.statuses[3].error.is_some());
    assert_eq!(report.candidates.len(),2);
    assert_eq!(report.candidates[0].found_in,[DiscoverySource::Arxiv,DiscoverySource::Crossref]);
    assert_eq!(report.candidates[0].work.doi,"10.1000/a");
    let requests = routes.requests();
    assert_eq!(requests.len(),5);
    assert!(requests.iter().all(|req|req.timeout_ms>0 && req.timeout_ms<=5000));
    assert!(requests.iter().any(|req|req.url.contains("query.title=neural%20beam&rows=10")));
    assert!(requests.iter().all(|req|[ARXIV,CROSSREF,ESEARCH,EFETCH,PREPRINTS].iter().any(|base| req.url.starts_with(base))));
}

struct Calendar { today:String, recent:String, old:String, future:String, earliest:String }
/// 生成当天、近期及超出检索窗口的日期样本。
fn calendar() -> Calendar {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.query_row("SELECT date('now'),date('now','-2 days'),date('now','-20 days'),date('now','+2 days'),date('now','-7 days')",[],|r|Ok(Calendar{today:r.get(0)?,recent:r.get(1)?,old:r.get(2)?,future:r.get(3)?,earliest:r.get(4)?})).unwrap()
}
/// 将日期字符串拆分为数字年月日。
fn parts(date:&str)->Vec<u64>{date.split('-').map(|p|p.parse().unwrap()).collect()}

/// 为各学术源准备日期窗口内外的文献响应。
fn recent_routes(days:&Calendar) -> Routes {
    let mut routes = Routes {concurrent:5,..Default::default()};
    routes.reply(ARXIV,atom(&[atom_entry(1,"Recent arxiv","",&days.recent),atom_entry(2,"Old arxiv","",&days.old)]));
    routes.json(CROSSREF,json!({"message":{"items":[
        crossref("Recent crossref","10.1000/recent",&parts(&days.recent)),crossref("Old crossref","10.1000/old",&parts(&days.old)),
        crossref("Partial crossref","10.1000/partial",&parts(&days.today)[..2]),crossref("Future crossref","10.1000/future",&parts(&days.future))
    ]}}));
    pubmed(&mut routes,vec![pubmed_entry(1,"Recent med",&days.recent),pubmed_entry(2,"Old med",&days.old),pubmed_entry(3,"Month med",&days.today[..7])]);
    routes.json(PREPRINTS,json!({"hitCount":2,"resultList":{"result":[preprint(1,"Recent preprint",&days.recent),preprint(2,"Old preprint",&days.old)]}}));
    routes.json(S2,json!({"data":[s2(1,"Old S2",json!(days.old)),s2(2,"Partial S2",Value::Null),s2(3,"Recent S2",json!(days.recent)),s2(4,"Future S2",json!(days.future))]}));
    routes
}

/// 验证指定来源按准确日期筛选并去除重复来源。
#[test]
fn every_source_filters_exact_dates_and_only_requested_sources() {
    let days = calendar();
    let routes = Arc::new(recent_routes(&days));
    let report = client(routes.clone()).search_multi(&json!({"query":"actual terms","sources":"arxiv,crossref,pubmed,preprints,semantic_scholar,arxiv","days":7,"limit":5}),&CancelToken::new()).unwrap();
    assert_eq!(report.statuses.len(),5);
    assert!(report.statuses.iter().all(|status|status.count==1 && status.error.is_none()));
    assert_eq!(report.candidates.len(),5);
    assert!(report.candidates.iter().all(|candidate|candidate.work.pubdate==days.recent));
    let urls:Vec<_> = routes.requests().into_iter().map(|r|r.url).collect();
    assert_eq!(urls.len(),6);
    assert!(urls.iter().any(|url| url.starts_with(ARXIV) && url.contains(&days.earliest.replace('-',"")) && url.contains(&days.today.replace('-',""))));
    assert!(urls.iter().any(|url| url.starts_with(CROSSREF) && url.contains(&format!("from-pub-date:{},until-pub-date:{}",days.earliest,days.today))));
    assert!(urls.iter().any(|url| url.starts_with(ESEARCH) && url.contains(&format!("datetype=pdat&mindate={}&maxdate={}",days.earliest.replace('-',"/"),days.today.replace('-',"/")))));
    assert!(urls.iter().any(|url| url.starts_with(PREPRINTS) && url.contains(&days.earliest) && url.contains(&days.today)));
    assert!(urls.iter().any(|url| url.starts_with(S2) && url.contains("limit=25") && url.contains("publicationDate")));
}

/// 验证各源输出上限及S2超量获取后截取结果。
#[test]
fn explicit_limits_and_s2_overfetch_still_respect_output_limit() {
    let days=calendar();
    let mut routes=Routes::default();
    routes.json(CROSSREF,json!({"message":{"items":(0..60).map(|n|crossref(&format!("Crossref unique {n}"),&format!("10.1000/{n}"),&[2023,1,1])).collect::<Vec<_>>()}}));
    routes.json(S2,json!({"data":[s2(1,"Older study",json!(days.old)),s2(2,"First recent study",json!(days.recent)),s2(3,"Second recent study",json!(days.recent))]}));
    let routes=Arc::new(routes);
    let client=client(routes.clone());
    let report=client.search_multi(&json!({"query":"query only","sources":"crossref","limit":50}),&CancelToken::new()).unwrap();
    assert_eq!(report.candidates.len(),50);
    let recent=client.search_multi(&json!({"query":"query only","sources":"semantic_scholar","limit":1,"days":7}),&CancelToken::new()).unwrap();
    assert_eq!(recent.candidates.len(),1);
    assert_eq!(recent.candidates[0].work.title,"First recent study");
    let requests=routes.requests();
    assert_eq!(requests.len(),2);
    assert!(requests[0].url.contains("rows=50"));
    assert!(requests[1].url.contains("limit=5"));
    assert!(!requests[1].headers.contains_key("x-api-key"));
    assert!(!requests[0].headers.contains_key("x-api-key"));
}

/// 验证非法检索参数和预先取消均不发送请求。
#[test]
fn invalid_args_and_pre_cancel_do_not_send() {
    let routes=Arc::new(Routes::default());
    let client=client(routes.clone());
    let invalid = [json!({}), json!({"query":" "}), json!({"query":"q","sources":""}),
        json!({"query":"q","sources":"openalex"}), json!({"query":"q","sources":["arxiv"]}),
        json!({"query":"q","limit":0}), json!({"query":"q","limit":51}), json!({"query":"q","limit":1.2}),
        json!({"query":"q","days":-1}), json!({"query":"q","days":u64::MAX}), json!({"query":"q","unknown":true})];
    for args in invalid {
        assert!(client.search_multi(&args,&CancelToken::new()).is_err(),"{args}");
    }
    let cancel=CancelToken::new();cancel.cancel();
    assert!(client.search_multi(&json!({"query":"q"}),&cancel).is_err());
    assert!(routes.requests().is_empty());
}

/// 验证PubMed搜索后取消会阻止详情请求。
#[test]
fn cancellation_between_pubmed_requests_prevents_fetch() {
    let mut routes=Routes{cancel_on_search:true,..Default::default()};
    pubmed(&mut routes,vec![pubmed_entry(1,"Synthetic","2024-01-02")]);
    let routes=Arc::new(routes);
    let cancel=CancelToken::new();
    assert!(client(routes.clone()).search_multi(&json!({"query":"q","sources":"pubmed"}),&cancel).is_err());
    assert!(cancel.is_cancelled());
    assert_eq!(routes.requests().len(),1);
    assert!(routes.requests()[0].url.starts_with(ESEARCH));
}

/// 验证合法零结果与计数矛盾分别处理。
#[test]
fn valid_zero_hits_and_malformed_counts_are_distinct() {
    let mut routes=Routes::default();
    routes.json(CROSSREF,json!({"message":{"total-results":0}}));
    routes.json(S2,json!({"total":0,"data":[s2(1,"Inconsistent count",json!("2024-01-01"))]}));
    let routes=Arc::new(routes);
    let report=client(routes.clone()).search_multi(&json!({"query":"q","sources":"crossref,semantic_scholar"}),&CancelToken::new()).unwrap();
    assert!(report.candidates.is_empty());
    assert_eq!(report.statuses[0].count,0);
    assert!(report.statuses[0].error.is_none());
    assert!(report.statuses[1].error.is_some());
    assert_eq!(routes.requests().len(),2);
}

/// 验证arXiv跨版本合并无需查询OpenAlex。
#[test]
fn s2_arxiv_versions_dedupe_without_openalex_lookup() {
    let mut routes=Routes::default();
    routes.reply(ARXIV,atom(&[atom_entry(1,"Arxiv entry","","2024-01-02")]));
    routes.json(S2,json!({"data":[{"paperId":"synthetic","title":"Alternate title","externalIds":{"ArXiv":"2401.00001v5"},"publicationDate":"2024-01-02","abstract":"Longer publisher abstract from second source"}]}));
    let routes=Arc::new(routes);
    let report=client(routes.clone()).search_multi(&json!({"query":"q","sources":"arxiv,semantic_scholar"}),&CancelToken::new()).unwrap();
    assert_eq!(report.candidates.len(),1);
    assert_eq!(report.candidates[0].found_in,[DiscoverySource::Arxiv,DiscoverySource::SemanticScholar]);
    assert_eq!(report.candidates[0].work.abstract_text,"Longer publisher abstract from second source");
    assert_eq!(routes.requests().len(),2);
}
