//! 调研工具输入校验、真实存活 ID 与 DOI 详情回归。
use litboard_agent::{ApprovalLedger, PermissionMode, ResearchToolDeps, ToolExecutionContext, ToolOutcome, ToolRegistry, WebSearchConfig, register_research_tools};
use litboard_net::{CancelToken, HttpResponse, MockHttpClient};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{LiveDiscoveryClient, ResearchWork, SharedResearchDb};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// 注册默认禁用语义访问的测试调研工具。
fn registry(http: &MockHttpClient, db: Arc<SharedResearchDb>, cancel: &CancelToken) -> ToolRegistry {
    registry_with_mode(http, db, cancel, false)
}

/// 注入本轮语义选择和测试 HTTP 通道。
fn registry_with_mode(http: &MockHttpClient, db: Arc<SharedResearchDb>, cancel: &CancelToken, enabled: bool) -> ToolRegistry {
    let mut registry = ToolRegistry::with_defaults();
    let workspace = WorkspaceSnapshot { papers: vec![], notes: vec![], folders: vec![], saved_searches: vec![],
        tag_colors: Default::default(), tag_color_records: vec![] };
    let http: Arc<dyn litboard_net::HttpClient> = Arc::new(http.clone());
    register_research_tools(&mut registry, ResearchToolDeps {
        workspace: Arc::new(workspace), fulltext: None, research_db: db,
        discovery: LiveDiscoveryClient::new(http.clone()).with_semantic_access(enabled), http,
        graph_slot: Arc::new(Mutex::new(None)), session_store: None,
        web_search: WebSearchConfig { enabled:false, api_key:String::new(), base_url:String::new() },
        cancel: cancel.clone(),
    });
    registry
}

/// 以完整权限执行指定调研工具并取得结果。
fn execute(registry: &ToolRegistry, name: &str, args: Value, cancel: &CancelToken) -> Result<Value, litboard_agent::AgentError> {
    let mut approvals = ApprovalLedger::default();
    let mut context = ToolExecutionContext {
        session_id: "session", turn_id: "turn", call_id: "call", permission_mode: PermissionMode::Full,
        approvals: &mut approvals, cancel,
    };
    match registry.execute(name, &args, &mut context)? {
        ToolOutcome::ReadOnly(value) => Ok(value),
        _ => panic!("expected read result"),
    }
}

/// 无效来源/文献类型在发送请求之前返回错误。
#[test]
fn invalid_discovery_parameters_do_not_start_requests() {
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let registry = registry(&http, db, &cancel);
    for args in [json!({"query":"test","sources":["invalid"]}), json!({"query":"test","sources":[]}),
        json!({"query":"test","documentType":"invalid"}), json!({"query":"test","yearFrom":2025,"yearTo":2024})] {
        assert!(execute(&registry, "find_literature", args, &cancel).is_err());
    }
    assert!(http.recorded_requests().is_empty());
    let failed = execute(&registry, "find_literature", json!({"query":"test","sources":["crossref"]}), &cancel).unwrap();
    assert_eq!(failed["ok"], false);
}

/// 返回可读的最终 workId，并接受 DOI 查询详情。
#[test]
fn discovery_tool_returns_stored_identity_and_supports_doi() {
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    db.with_db_mut(|d| d.upsert_works(&[ResearchWork { id:"W123".into(), doi:"10.1000/match".into(), title:"Existing".into(), ..Default::default() }])).unwrap();
    http.push_response(Ok(HttpResponse { status:200, headers:Default::default(),
        body:br#"{"message":{"items":[{"DOI":"10.1000/match","title":["Existing"]}]}}"#.to_vec() }));
    let registry = registry(&http, db, &cancel);
    let results = execute(&registry, "find_literature", json!({"query":"Existing","sources":["crossref"]}), &cancel).unwrap();
    assert_eq!(results["works"][0]["workId"], "W123");
    let detail = execute(&registry, "get_research_work", json!({"doi":"https://doi.org/10.1000/match"}), &cancel).unwrap();
    assert_eq!(detail["id"], "W123");
}

/// 使用旧工具名检索，明确报告每个来源的状态和存活 ID。
#[test]
fn search_papers_restores_discovery_without_vectors() {
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let registry = registry(&http, db, &cancel);
    http.push_response(Ok(HttpResponse { status: 200, headers: Default::default(),
        body: br#"{"results":[{"id":"https://openalex.org/W139","title":"Orbital mechanics","publication_year":2025}]}"#.to_vec() }));
    http.push_response(Ok(HttpResponse { status: 503, headers: Default::default(), body: vec![] }));
    let args = json!({"query":"orbit","sources":["openalex","crossref"], "limit":3});
    let result = execute(&registry, "search_papers", args, &cancel).unwrap();
    assert_eq!(result["works"][0]["workId"], "W139");
    assert_eq!(result["retrySources"], json!(["crossref"]));
    assert_eq!(result["routes"][0]["status"], "ok");
    assert!(http.recorded_requests()[0].url.contains("search=orbit"));
    assert!(!http.recorded_requests()[0].url.contains("search.semantic"));
    let blocked = json!({"query":"sensitive draft","mode":"semantic"});
    assert!(execute(&registry, "search_papers", blocked, &cancel).is_err());
    assert_eq!(http.recorded_requests().len(), 2);
    assert!(registry.spec_of("semantic_search").is_none());
}

/// 精确标识优先本地解析，标题歧义必须明确返回。
#[test]
fn exact_resolution_is_local_before_network() {
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let article = |id: &str, doi: &str| ResearchWork {
        id:id.into(), doi:doi.into(), title:"Example Paper".into(), ..Default::default()
    };
    db.with_db_mut(|d| d.upsert_works(&[article("W1","10.1234/alpha"),article("W2","10.1234/beta")])).unwrap();
    let registry = registry(&http, db, &cancel);
    for query in ["https://doi.org/10.1234/Alpha", "https://openalex.org/W1"] {
        let out = execute(&registry, "get_work", json!({"query":query}), &cancel).unwrap();
        assert_eq!(out["workId"], "W1");
        assert_eq!(out["source"], "local");
    }
    assert!(execute(&registry, "get_work", json!({"query":"Example Paper"}), &cancel).is_err());
    assert!(http.recorded_requests().is_empty());
}

/// 只有本轮授权和语义模式同时出现才能发送语义请求。
#[test]
fn semantic_mode_is_explicit_scoped_and_only_uses_openalex() {
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let registry = registry_with_mode(&http, db.clone(), &cancel, true);
    let query = json!({"query":"自然语言解释","mode":"semantic","yearFrom":0});
    for args in [json!({"query":"x".repeat(1501),"mode":"semantic"}),
        json!({"query":"abc","mode":"semantic","sources":["crossref"]})] {
        assert!(execute(&registry, "search_papers", args, &cancel).is_err());
    }
    assert!(http.recorded_requests().is_empty());
    http.push_response(Ok(HttpResponse { status: 200, headers: Default::default(), body:
        br#"{"results":[{"id":"https://openalex.org/W197","title":"Meaning search","publication_year":2019}]}"#.to_vec() }));
    let result = execute(&registry, "search_papers", query.clone(), &cancel).unwrap();
    let calls = http.recorded_requests();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].url.starts_with("https://api.openalex.org/works?search.semantic="));
    assert!(!calls[0].url.contains("publication_year"));
    assert_eq!(result["mode"], "semantic");
    assert_eq!(result["works"][0]["workId"], "W197");
    let next = registry_with_mode(&http, db, &cancel, false);
    assert!(execute(&next, "search_papers", query, &cancel).is_err());
    assert_eq!(http.recorded_requests().len(), 1);
}

/// 不接受相冲突的 DOI，精确回退落库后不再重复请求。
#[test]
fn crossref_fallback_keeps_requested_doi_and_persisted_identity() {
    let http = MockHttpClient::default();
    let cancel = CancelToken::new();
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let reg = registry(&http, db, &cancel);
    for body in [r#"{"id":"W2","doi":"10.1234/wrong","title":"Another paper"}"#,
        r#"{"message":{"DOI":"10.1234/correct","title":["Example paper"]}}"#] {
        http.push_response(Ok(HttpResponse { status: 200, headers: Default::default(), body: body.as_bytes().to_vec() }));
    }
    let query = json!({"query":"10.1234/correct"});
    let first = execute(&reg, "get_work", query.clone(), &cancel).unwrap();
    assert_eq!(first["source"], "crossref");
    assert_eq!(first["doi"], "10.1234/correct");
    assert!(!first["workId"].as_str().unwrap().is_empty());
    let next = execute(&reg, "get_work", query, &cancel).unwrap();
    assert_eq!(next["workId"], first["workId"]);
    assert_eq!(next["source"], "local");
    assert_eq!(http.recorded_requests().len(), 2);
}

#[path = "discovery_tool_parity/evidence.rs"]
mod evidence;

#[path="discovery_tool_parity/rank_integration.rs"]
mod rank_integration;
#[path="discovery_tool_parity/collection_contract.rs"]
mod collection_contract;
