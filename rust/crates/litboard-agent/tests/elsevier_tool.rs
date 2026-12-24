//! Elsevier 工具隔离测试：真实注册、回填、权限、单跳及并发保护。

use litboard_agent::{AgentError, ApprovalLedger, PermissionMode, ResearchToolDeps, ToolExecutionContext, ToolOutcome, ToolRegistry, WebSearchConfig, permissions::ApprovalGrant};
use litboard_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, LiveHttpClient, MockHttpClient, NetError, SseStream};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{LiveDiscoveryClient, ResearchWork, SharedResearchDb, WorkQuery, WorkTextPatch};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, Mutex}, io::{Read, Write}, net::TcpListener};

const NAME: &str = "fetch_elsevier_abstracts";
const KEY: &str = "SYNTHETIC_ELSEVIER_SECRET_0123";

/// 创建含已有摘要和正文的隔离测试库。
fn fixture() -> Arc<SharedResearchDb> {
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    db.with_db_mut(|db| {
        db.upsert_works(&[work("W1","10.1000/a","Existing abstract"), work("W2","10.1000/b",""), work("W3","","")]).unwrap();
        db.upsert_fulltext("W2", "original body sentinel").unwrap();
    });
    db
}

/// 构造带原始题录字段和摘要的测试文献。
fn work(id: &str, doi: &str, abstract_text: &str) -> ResearchWork {
    ResearchWork { id:id.into(), doi:doi.into(), title:format!("Original {id}"), abstract_text:abstract_text.into(),
        snippet:"original snippet".into(), year:Some(2023), source_name:"original journal".into(), cited_by:4, ..Default::default() }
}

/// 注册注入模拟传输及密钥的摘要抓取工具。
fn registry(db: Arc<SharedResearchDb>, http: Arc<dyn HttpClient>, key: &str) -> ToolRegistry {
    let mut registry = ToolRegistry::default();
    let discovery = LiveDiscoveryClient::new(http.clone()).with_scopus("https://unused.invalid".into(), key.into());
    litboard_agent::register_research_tools(&mut registry, ResearchToolDeps {
        workspace: Arc::new(serde_json::from_value::<WorkspaceSnapshot>(json!({"papers":[]})).unwrap()), fulltext:None, research_db:db, http, discovery,
        graph_slot:Arc::new(Mutex::new(None)), session_store:None, web_search:WebSearchConfig { enabled:false, api_key:String::new(), base_url:String::new() },
        cancel:CancelToken::new(),
    });
    registry
}

/// 按指定权限和审批账本调用摘要抓取工具。
fn invoke(reg: &ToolRegistry, args: Value, mode: PermissionMode, approvals: &mut ApprovalLedger) -> Result<Value, AgentError> {
    let cancel = CancelToken::new();
    let mut ctx = ToolExecutionContext { session_id:"session",turn_id:"turn",call_id:"call",permission_mode:mode,approvals,cancel:&cancel };
    match reg.execute(NAME, &args, &mut ctx)? { ToolOutcome::ReadOnly(value) => Ok(value), _ => panic!("expected receipt") }
}

/// 以完整权限调用摘要抓取工具并取回执。
fn call(reg: &ToolRegistry, args: Value) -> Value {
    invoke(reg, args, PermissionMode::Full, &mut ApprovalLedger::default()).unwrap()
}

/// 构造符合出版商接口结构的模拟摘要响应。
fn response(doi: &str, text: Value) -> HttpResponse {
    HttpResponse { status:200, headers:HashMap::new(), body:json!({"abstracts-retrieval-response":{"coredata":{
        "prism:doi":doi,"dc:title":"Remote title","prism:publicationName":"Remote source","dc:identifier":"SCOPUS_ID:123","dc:description":text
    }}}).to_string().into_bytes() }
}

/// 按文献 ID 读取测试库中的调研题录。
fn get(db: &SharedResearchDb, id: &str) -> ResearchWork {
    db.with_db(|db| db.get_works(&[id.into()]).unwrap().remove(0))
}

/// 验证审批后回填保留已有摘要，仅更新摘要及索引。
#[test]
fn approved_batch_preserves_existing_and_updates_only_abstract_and_fts() {
    let db = fixture();
    let before = get(&db,"W2");
    let http = MockHttpClient::default();
    let reg = registry(db.clone(), Arc::new(http.clone()), KEY);
    assert!(litboard_agent::research_tool_definitions().iter().any(|def| def.name == NAME));
    assert!(reg.spec_of(NAME).unwrap().policy.is_sensitive);
    let args = json!({"query":"https://openalex.org/W1,W2,W3,W4","input_type":"work_id","approved":true});
    let mut approvals = ApprovalLedger::default();
    assert!(matches!(invoke(&reg,args.clone(),PermissionMode::Auto,&mut approvals),Err(AgentError::ApprovalRequired{..})));
    assert!(http.recorded_requests().is_empty());
    approvals.grant(ApprovalGrant { session_id:"session".into(),turn_id:"turn".into(),call_id:"call".into(),tool_name:NAME.into() });
    http.push_response(Ok(response("10.1000/a", json!("Remote A"))));
    http.push_response(Ok(response("10.1000/b", json!({"ce:para":[{"$":"<b>publisher</b> abstract"},"独立检索词"]}))));
    let result = invoke(&reg,args,PermissionMode::Auto,&mut approvals).unwrap();
    assert_eq!(result["found"],2);
    assert_eq!(result["updated"],1);
    assert_eq!(result["results"][0]["library"],"preserved");
    assert_eq!(result["results"][2]["status"],"missing_doi");
    assert_eq!(result["results"][3]["status"],"work_not_found");
    assert_eq!(get(&db,"W1").abstract_text,"Existing abstract");
    assert_only_abstract_changed(&db, before);
    let requests = http.recorded_requests();
    assert_eq!(requests.len(),2);
    assert_eq!(requests[1].url,"https://api.elsevier.com/content/abstract/doi/10.1000%2Fb?view=META_ABS");
    assert_eq!(requests[1].headers.get("X-ELS-APIKey").unwrap(),KEY);
}

/// 验证摘要及来源更新后其他题录和正文检索仍正确。
fn assert_only_abstract_changed(db: &SharedResearchDb, mut before: ResearchWork) {
    before.abstract_text = "publisher abstract 独立检索词".into();
    before.evidence_providers.abstract_provider = Some("elsevier".into());
    assert_eq!(get(db,"W2"),before);
    db.with_db(|db| {
        for q in ["独立检索词","original body sentinel"] {
            assert_eq!(db.query_works(&WorkQuery { q:q.into(), ..Default::default() }).unwrap().works[0].id,"W2");
        }
    });
}

/// 验证只读及覆盖选项、无匹配题录和部分请求失败。
#[test]
fn readonly_overwrite_unmatched_doi_and_http_partial_failures() {
    let db = fixture();
    let http = MockHttpClient::default();
    let reg = registry(db.clone(),Arc::new(http.clone()),KEY);
    http.push_response(Ok(response("10.1000/a",json!("Short"))));
    let read = call(&reg,json!({"query":"DOI:10.1000/A","overwrite":true,"update_library":false}));
    assert_eq!(read["results"][0]["abstract"],"Short");
    assert_eq!(get(&db,"W1").abstract_text,"Existing abstract");
    http.push_response(Ok(response("10.1000/a",json!("Short"))));
    http.push_response(Ok(response("10.1000/absent",json!("Unmatched"))));
    http.push_response(Err(NetError::HttpStatus { status:403,retry_after_secs:None,body_snippet:KEY.into() }));
    let written = call(&reg,json!({"query":"10.1000/a,10.1000/absent,10.1000/b,invalid","overwrite":true}));
    assert_eq!(written["updated"],1);
    assert_eq!(get(&db,"W1").abstract_text,"Short");
    assert_eq!(written["results"][1]["library"],"no_matching_row");
    assert_eq!(written["results"][2]["status"],"not_entitled");
    assert_eq!(written["results"][3]["status"],"invalid_doi");
    assert!(!written.to_string().contains(KEY));
    assert!(get(&db,"W2").abstract_text.is_empty());
}

/// 验证拒绝重定向及错误身份，空摘要跳过且密钥脱敏。
#[test]
fn redirect_mismatch_empty_and_key_echo_are_safe() {
    let db = fixture();
    let http = MockHttpClient::default();
    let reg = registry(db.clone(),Arc::new(http.clone()),KEY);
    http.push_response(Ok(HttpResponse {status:302,headers:HashMap::from([("Location".into(),"https://other.invalid".into())]),body:KEY.into()}));
    http.push_response(Ok(response("10.1000/wrong",json!("Wrong abstract"))));
    http.push_response(Ok(response("10.1000/b",json!(""))));
    http.push_response(Ok(response("10.1000/b",json!(format!("Abstract {KEY}")))));
    let result = call(&reg,json!({"query":"10.1000/b,10.1000/b,10.1000/b,10.1000/b"}));
    assert_eq!(http.recorded_requests().len(),4);
    assert_eq!(result["results"][0]["status"],"redirect_refused");
    assert_eq!(result["results"][1]["status"],"doi_mismatch");
    assert_eq!(result["results"][2]["status"],"no_abstract");
    assert_eq!(result["updated"],1);
    assert!(!result.to_string().contains(KEY));
    assert_eq!(get(&db,"W2").abstract_text,"Abstract [redacted]");
}

struct UnknownTransport;
impl HttpClient for UnknownTransport {
    /// 遇未知传输的普通请求即触发测试失败。
    fn send(&self,_:&HttpRequest,_:&CancelToken)->Result<HttpResponse,NetError>{ panic!("unknown transport must never send") }
    /// 遇未知传输的流式请求即触发测试失败。
    fn send_stream(&self,_:&HttpRequest,_:&CancelToken)->Result<SseStream,NetError>{ panic!("unexpected stream") }
}

/// 验证未知传输安全失败，参数无效时不发送请求。
#[test]
fn unknown_transport_fails_closed_and_invalid_args_never_send() {
    let reg = registry(fixture(),Arc::new(UnknownTransport),KEY);
    assert_eq!(call(&reg,json!({"query":"10.1000/b"}))["results"][0]["status"],"transport_failed");
    for args in [json!({"query":""}),json!({"query":"10.1000/a","input_type":"url"}),json!({"query":"10.1000/a","update_library":"false"}),json!({"query":vec!["x";26].join(",")}),json!({"query":"10.1000/a","url":"https://other.invalid"})] {
        assert!(invoke(&reg,args,PermissionMode::Full,&mut ApprovalLedger::default()).is_err());
    }
    let missing = registry(fixture(),Arc::new(UnknownTransport),"");
    assert!(invoke(&missing,json!({"query":"10.1000/a"}),PermissionMode::Full,&mut ApprovalLedger::default()).is_err());
}

struct ConcurrentEdit { db: Arc<SharedResearchDb> }
impl HttpClient for ConcurrentEdit {
    /// 确保并发编辑测试只能走单跳请求入口。
    fn send(&self,_:&HttpRequest,_:&CancelToken)->Result<HttpResponse,NetError>{ panic!("must use send_once") }
    /// 禁止并发编辑测试发起流式请求。
    fn send_stream(&self,_:&HttpRequest,_:&CancelToken)->Result<SseStream,NetError>{ panic!("unexpected stream") }
    /// 单跳请求期间模拟用户并发修改摘要。
    fn send_once(&self,_:&HttpRequest,_:&CancelToken)->Result<HttpResponse,NetError>{
        self.db.with_db_mut(|db| db.update_work_text("W2",&WorkTextPatch{title:None,abstract_text:Some("concurrent user edit".into())},"user").unwrap());
        Ok(response("10.1000/b",json!("Stale publisher data")))
    }
}

/// 验证覆盖模式保留请求期间同身份的用户编辑。
#[test]
fn overwrite_does_not_replace_concurrent_same_identity_edit() {
    let db = fixture();
    let reg = registry(db.clone(),Arc::new(ConcurrentEdit{db:db.clone()}),KEY);
    let result = call(&reg,json!({"query":"W2","input_type":"work_id","overwrite":true}));
    assert_eq!(result["results"][0]["library"],"conflict");
    assert_eq!(result["results"][0]["conflicts"],1);
    assert_eq!(get(&db,"W2").abstract_text,"concurrent user edit");
}

/// 验证回执保留全部结果状态且符合 JSON 大小预算。
#[test]
fn output_has_all_statuses_within_json_budget() {
    let http = MockHttpClient::default();
    let reg = registry(fixture(),Arc::new(http.clone()),KEY);
    for _ in 0..25 { http.push_response(Ok(response("10.1000/b",json!("长摘要\"".repeat(2000))))); }
    let result = call(&reg,json!({"query":vec!["10.1000/b";25].join(","),"update_library":false}));
    assert_eq!(result["found"],25);
    assert_eq!(result["results"].as_array().unwrap().len(),25);
    assert!(result.to_string().len()<=11_500);
    assert_eq!(result["results"][24]["truncated"],true);
}

/// 验证有限重试、长等待退避和缺失记录回执。
#[test]
fn finite_retry_respects_long_retry_after_and_reports_missing_records() {
    let http = MockHttpClient::default();
    let reg = registry(fixture(),Arc::new(http.clone()),KEY);
    for (status, delay) in [(429,0),(503,3600),(404,0)] {
        http.push_response(Ok(HttpResponse {status,headers:HashMap::from([("Retry-After".into(),delay.to_string())]),body:vec![]}));
        if status == 429 { http.push_response(Ok(response("10.1000/b",json!("Recovered")))); }
    }
    let result = call(&reg,json!({"query":"10.1000/b,10.1000/a,10.1000/none"}));
    assert_eq!(result["results"][0]["status"],"found");
    assert_eq!(result["results"][1]["status"],"retry_later");
    assert_eq!(result["results"][2]["status"],"not_found");
    assert_eq!(http.recorded_requests().len(),4);
}

struct CancelAfterFetch;
impl HttpClient for CancelAfterFetch {
    /// 确保取消测试只能走单跳请求入口。
    fn send(&self,_:&HttpRequest,_:&CancelToken)->Result<HttpResponse,NetError>{ panic!("must use send_once") }
    /// 禁止取消测试发起流式请求。
    fn send_stream(&self,_:&HttpRequest,_:&CancelToken)->Result<SseStream,NetError>{ panic!("unexpected stream") }
    /// 单跳请求收到后模拟取消并返回摘要。
    fn send_once(&self,_:&HttpRequest,cancel:&CancelToken)->Result<HttpResponse,NetError>{
        cancel.cancel();
        Ok(response("10.1000/b",json!("Cancelled abstract")))
    }
}

/// 验证取消阻止摘要写入及后续请求。
#[test]
fn cancellation_prevents_write_and_later_requests() {
    let db = fixture();
    let reg = registry(db.clone(),Arc::new(CancelAfterFetch),KEY);
    let result = call(&reg,json!({"query":"10.1000/b,10.1000/a"}));
    assert_eq!(result["results"][0]["library"],"cancelled");
    assert_eq!(result["results"][1]["status"],"cancelled");
    assert_eq!(result["updated"],0);
    assert!(get(&db,"W2").abstract_text.is_empty());
}

/// 验证真实单跳传输拒绝跟随同源重定向。
#[test]
fn live_single_hop_never_follows_same_origin_redirect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/first",listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0;2048];
        let size = stream.read(&mut request).unwrap();
        assert!(request[..size].starts_with(b"GET /first "));
        stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: /second\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        listener
    });
    let mut request = HttpRequest::get(url);
    request.headers.insert("X-ELS-APIKey".into(),KEY.into());
    request.timeout_ms = 2000;
    let result = LiveHttpClient::for_llm().send_once(&request,&CancelToken::new()).unwrap();
    assert_eq!(result.status,302);
    let listener = server.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(),std::io::ErrorKind::WouldBlock);
}
