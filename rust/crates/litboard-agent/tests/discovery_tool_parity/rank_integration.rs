//! 通过工具注册表和真实调研库验证检索、质量与权限的统一顺序。
use super::*;
use litboard_research::{quality::RankConfig,acquisition::PdfAccess};
use litboard_agent::research_tool_definitions;

struct TestHost {
    reg:ToolRegistry,
    db:Arc<SharedResearchDb>,
    http:MockHttpClient,
    rank:MockHttpClient,
    cancel:CancelToken,
}

impl TestHost {
    /// 各服务使用独立伪凭据和响应队列。
    fn new() -> Self {
        let db=Arc::new(SharedResearchDb::open_in_memory().unwrap());
        let (http,rank)=(MockHttpClient::default(),MockHttpClient::default());
        let cancel=CancelToken::new();
        let mut reg=ToolRegistry::with_defaults();
        let config=RankConfig {provider:"auto".into(),scigreat_key:"scigreat-synthetic".into(),
            easyscholar_key:"easyscholar-synthetic".into()};
        let discovery=LiveDiscoveryClient::new(Arc::new(http.clone()))
            .with_scopus("https://api.elsevier.com".into(),"elsevier-synthetic".into())
            .with_rank_service(config,Arc::new(rank.clone()))
            .with_pdf_fetch(Arc::new(http.clone()),PdfAccess::default());
        register_research_tools(&mut reg,ResearchToolDeps {
            workspace: Arc::new(serde_json::from_value(json!({"papers":[]})).unwrap()),
            fulltext:None,research_db:db.clone(),http:Arc::new(http.clone()),discovery,
            graph_slot:Arc::new(Mutex::new(None)),session_store:None,cancel:cancel.clone(),
            web_search:WebSearchConfig {enabled:false,api_key:String::new(),base_url:String::new()},
        });
        Self {reg,db,http,rank,cancel}
    }

    /// 提供一次普通检索和三种期刊等级。
    fn discoveries(&self) {
        let results:Vec<_>=[(1,"One"),(2,"Two"),(3,"")].into_iter().map(|(i,name)|json!({
            "id":format!("W{n}",n=100+i),"title":format!("Studies of ice sample {i}"),"publication_year":2025,
            "primary_location":{"source":{"display_name":name}},
            "abstract_inverted_index":{"ice":[0],"transfers":[1],"heat":[2]}
        })).collect();
        push(&self.http,200,json!({"results":results}));
        push(&self.rank,200,json!({"code":200,"results":[
            {"data":{"jcr":"Q1","imf":"12.0","cas":"1区"}},{"data":{"jcr":"Q3","imf":"2.8","cas":"3区"}}
        ]}));
    }
}

/// 每个入口使用可追踪的注入响应。
fn push(client:&MockHttpClient,status:u16,body:Value) {
    client.push_response(Ok(HttpResponse{status,headers:Default::default(),body:body.to_string().into_bytes()}));
}

/// 未匹配及未知期刊不进入数据库，后续离线论点检索复用缓存。
#[test]
fn search_and_offline_evidence_only_keep_passing_references() {
    let host=TestHost::new();
    host.discoveries();
    let args=json!({"query":"ice","journal_rank":"JCR Q1+IF>=5"});
    let out=execute(&host.reg,"search_keyword",args,&host.cancel).unwrap();
    assert_eq!(out["quality"]["total"],3,"{out}");
    assert_eq!(out["quality"]["unknown"],1);
    assert_eq!(out["quality"]["unmatched"],1);
    assert_eq!(out["count"],1);
    assert!(out["works"][0]["journalRank"].as_str().unwrap().contains("JCR Q1"));
    assert_eq!(host.db.with_db(|d|d.stats().unwrap().total),1);
    let offline=json!({"claims":["ice transfers heat"],"remote_claim_budget":0,"publication_year":"2024-2025","journal_rank":"JCR Q1"});
    let evidence=execute(&host.reg,"find_literature",offline,&host.cancel).unwrap();
    assert_eq!(evidence["candidateTotal"],1,"{evidence}");
    let until=json!({"claims":["ice transfers heat"],"remote_claim_budget":0,"publication_year":"<2025"});
    assert_eq!(execute(&host.reg,"find_literature",until,&host.cancel).unwrap()["candidateTotal"],0);
    assert_eq!(host.http.recorded_requests().len(),1);
    assert_eq!(host.rank.recorded_requests().len(),1);
    assert!(!out.to_string().contains("synthetic"));
}

/// Scopus 的授权回退与双渠道降级仍要给出真实入库回执。
#[test]
fn scopus_fallback_and_easyscholar_preserve_actual_metadata() {
    let host=TestHost::new();
    push(&host.http,403,json!({}));
    push(&host.http,200,json!({"search-results":{"entry":[{
        "eid":"2-s2.0-888","dc:title":"Additional survey","prism:doi":"10.1234/actual",
        "prism:publicationName":"Computing Journal","prism:issn":"1234-5678"
    }]}}));
    push(&host.rank,403,json!({}));
    push(&host.rank,200,json!({"code":200,"data":{"officialRank":{"all":{"pku":"北大核心","eii":"EI"}}}}));
    let out=execute(&host.reg,"search_scopus",json!({"query":"computing","journalRank":"北大核心+EI"}),&host.cancel).unwrap();
    assert_eq!(out["count"],1,"{out}");
    let requests=host.http.recorded_requests();
    assert_eq!(requests.len(),2);
    assert!(requests[0].url.contains("view=COMPLETE"));
    assert!(requests[1].url.contains("view=STANDARD"));
    let id=out["works"][0]["workId"].as_str().unwrap().to_owned();
    let stored=host.db.with_db(|d|d.get_works(&[id]).unwrap().pop().unwrap());
    assert!(stored.abstract_text.is_empty());
    assert!(stored.rank_badge.contains("北大核心"));
    assert_eq!(stored.doi,"10.1234/actual");
    assert!(!out.to_string().contains("synthetic"));
}

/// 不允许错误参数、本地向量工具或未批准正文下载偷偷发请求。
#[test]
fn schema_and_permission_guards_precede_search() {
    let host=TestHost::new();
    let defs=research_tool_definitions();
    for name in ["search_keyword","search_multi","search_papers","search_wanfang","search_chinese",
        "search_pubscholar","search_semantic","search_crossref","search_scopus","find_literature"] {
        let def=defs.iter().find(|d|d.name==name).unwrap();
        assert_eq!(def.parameters["properties"]["journal_rank"]["type"],"string");
        assert!(execute(&host.reg,name,json!({"query":"ice","journal_rank":"not_a_rank"}),&host.cancel).is_err());
    }
    assert!(defs.iter().all(|d|!d.name.contains("embedding") && d.name!="semantic_search"));
    let mut ledger=ApprovalLedger::default();
    let mut ctx=ToolExecutionContext {session_id:"s",turn_id:"t",call_id:"c",permission_mode:PermissionMode::Auto,
        approvals:&mut ledger,cancel:&host.cancel};
    let args=json!({"query":"ice","fetch_fulltext":true});
    let err=host.reg.execute("search_keyword",&args,&mut ctx);
    assert!(matches!(err,Err(litboard_agent::AgentError::ApprovalRequired {..})));
    for bad in [json!({"query":"ice","use_openalex_content_api":true}),json!({"query":"ice","fetch_fulltext":"yes"})] {
        assert!(execute(&host.reg,"search_keyword",bad,&host.cancel).is_err());
    }
    assert!(host.http.recorded_requests().is_empty() && host.rank.recorded_requests().is_empty());
}
