//! 已注册旧 AI 摘要补全工具的真实执行、级联来源和安全回执。
use litboard_agent::{ApprovalLedger,PermissionMode,ResearchToolDeps,ToolExecutionContext,ToolOutcome,ToolRegistry,WebSearchConfig};
use litboard_net::{CancelToken,MockHttpClient,HttpResponse,NetError};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{LiveDiscoveryClient,ResearchWork,SharedResearchDb};
use serde_json::{Value,json};
use std::{collections::HashMap,sync::{Arc,Mutex}};

const OA:&str="SYNTHETIC_OPENALEX_KEY";
const ELS:&str="SYNTHETIC_ELSEVIER_KEY";
/// 构造指定状态码和 JSON 内容的模拟响应。
fn response(status:u16,body:Value)->HttpResponse{HttpResponse{status,headers:HashMap::new(),body:body.to_string().into_bytes()}}
/// 构造含标识和摘要的测试调研题录。
fn work(id:&str,doi:&str,abs:&str)->ResearchWork{ResearchWork{id:id.into(),doi:doi.into(),title:format!("Test work {id}"),abstract_text:abs.into(),..Default::default()}}
/// 注册注入模拟传输及内存库的摘要回填工具。
fn registry(db:Arc<SharedResearchDb>,http:MockHttpClient)->ToolRegistry{
    let http=Arc::new(http);
    let mut registry=ToolRegistry::default();
    let discovery=LiveDiscoveryClient::new(http.clone()).with_service_keys(OA,"SYNTHETIC_S2",ELS);
    litboard_agent::register_research_tools(&mut registry,ResearchToolDeps{workspace:Arc::new(serde_json::from_value::<WorkspaceSnapshot>(json!({"papers":[]})).unwrap()),
        fulltext:None,research_db:db,http,discovery,graph_slot:Arc::new(Mutex::new(None)),session_store:None,
        web_search:WebSearchConfig{enabled:false,api_key:String::new(),base_url:String::new()},cancel:CancelToken::new()});
    registry
}
/// 以完整权限执行旧摘要回填工具并返回回执。
fn call(registry:&ToolRegistry,args:Value)->Value{
    let (mut approvals,cancel)=(ApprovalLedger::default(),CancelToken::new());
    let mut ctx=ToolExecutionContext{session_id:"test",turn_id:"turn",call_id:"call",permission_mode:PermissionMode::Full,approvals:&mut approvals,cancel:&cancel};
    match registry.execute("backfill_abstracts",&args,&mut ctx).unwrap(){ToolOutcome::ReadOnly(value)=>value,_=>panic!("expected actual receipt")}
}
/// 创建含有无摘要及缺 DOI 文献的测试库。
fn db()->Arc<SharedResearchDb>{
    let db=Arc::new(SharedResearchDb::open_in_memory().unwrap());
    db.with_db_mut(|db|db.upsert_works(&[work("W1","10.1000/a",""),work("W2","10.1000/b","existing"),work("W3","10.1000/c",""),work("W4","","")]).unwrap());
    db
}

/// 验证旧工具回填来源真实且保留已有摘要。
#[test]
fn old_tool_reports_actual_sources_and_does_not_overwrite_existing(){
    let db=db();let http=MockHttpClient::default();let registry=registry(db.clone(),http.clone());
    http.push_response(Ok(response(200,json!({"message":{"DOI":"10.1000/a"}}))));
    http.push_response(Err(NetError::Transport(OA.into())));
    http.push_response(Ok(response(200,json!({"abstracts-retrieval-response":{"coredata":{"prism:doi":"10.1000/a","dc:description":"restored elsevier"}}}))));
    http.push_response(Ok(response(200,json!({"message":{"DOI":"10.1000/c","abstract":"restored crossref"}}))));
    let result=call(&registry,json!({"workIds":["W1","W2","W3","W4","W5","W1"]}));
    assert_eq!(result["updatedCount"],2);assert_eq!(result["updatedIds"],json!(["W1","W3"]));
    assert_eq!(result["results"][0]["sources"][1]["status"],"transport_failed");
    assert_eq!(result["results"][0]["source"],"elsevier");assert_eq!(result["results"][2]["source"],"crossref");
    assert_eq!(result["results"][1]["status"],"preserved");assert_eq!(result["results"][3]["status"],"missing_doi");
    assert_eq!(result["results"][4]["status"],"work_not_found");assert_eq!(result["results"][5]["status"],"duplicate");
    assert!(!result.to_string().contains(OA));assert!(!result.to_string().contains(ELS));
    let requests=http.recorded_requests();assert_eq!(requests.len(),4);
    assert!(requests[1].url.contains(&format!("api_key={OA}")));assert_eq!(requests[2].headers.get("X-ELS-APIKey").map(String::as_str),Some(ELS));
    assert!(requests[2].url.starts_with("https://api.elsevier.com/") && requests[2].url.ends_with("?view=META_ABS"));
    db.with_db(|db|{let works=db.get_works(&["W1".into(),"W2".into(),"W3".into()]).unwrap();
        assert_eq!(works[0].evidence_providers.abstract_provider.as_deref(),Some("elsevier"));assert_eq!(works[1].abstract_text,"existing");
        assert_eq!(works[2].evidence_providers.abstract_provider.as_deref(),Some("crossref"));});
}

/// 验证身份不符时拒绝写入，遇限流暂停后续抓取。
#[test]
fn old_tool_rejects_identity_mismatch_and_pauses_on_rate_limit(){
    let db=db();let http=MockHttpClient::default();let registry=registry(db.clone(),http.clone());
    http.push_response(Ok(response(200,json!({"message":{"DOI":"10.1000/wrong","abstract":"wrong"}}))));
    http.push_response(Ok(response(429,json!({"error":OA}))));
    http.push_response(Ok(response(200,json!({"abstracts-retrieval-response":{"coredata":{"dc:description":"missing doi"}}}))));
    let result=call(&registry,json!({"workIds":["W1","W3"]}));
    assert_eq!(result["updatedCount"],0);assert_eq!(result["failedCount"],1);assert_eq!(result["rateLimited"],true);
    assert_eq!(result["results"][0]["sources"][0]["status"],"doi_mismatch");assert_eq!(result["results"][0]["sources"][2]["status"],"doi_mismatch");
    assert_eq!(result["results"][1]["status"],"rate_limited");assert_eq!(http.recorded_requests().len(),3);
    assert!(db.with_db(|db|db.get_works(&["W1".into()]).unwrap()[0].abstract_text.is_empty()));
}

/// 无 ID 轮转优先未尝试题录，自动批次只用通用元数据。
#[test]
fn no_ids_rotates_after_failure_and_does_not_implicitly_use_elsevier() {
    let db=db();
    let http=MockHttpClient::default();
    let registry=registry(db.clone(),http.clone());
    http.push_response(Ok(response(404,json!({}))));
    http.push_response(Ok(response(404,json!({}))));
    let first=call(&registry,json!({"limit":1}));
    assert_eq!(first["results"][0]["workId"],"W1");
    assert_eq!(first["attemptedCount"],1);
    assert_eq!(first["failedCount"],1);
    assert_eq!(first["done"],1);
    assert_eq!(first["stopped"],false);
    assert_eq!(http.recorded_requests().len(),2);
    http.push_response(Ok(response(200,json!({"message":{"DOI":"10.1000/c","abstract":"second target"}}))));
    let second=call(&registry,json!({"limit":1}));
    assert_eq!(second["updated"],1);
    assert_eq!(second["updatedIds"],json!(["W3"]));
    assert_eq!(db.with_db(|db|db.get_works(&["W3".into()]).unwrap()[0].abstract_text.clone()),"second target");
}
