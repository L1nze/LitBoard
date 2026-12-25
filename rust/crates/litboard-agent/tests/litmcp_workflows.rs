//! 独立验收 LitMCP 新入口，实际 ToolRegistry 与临时磁盘调研库。
use litboard_agent::{AgentError,ApprovalLedger,PermissionMode,ResearchToolDeps,SessionStore,ToolExecutionContext,ToolOutcome,ToolRegistry,WebSearchConfig,register_download_tools,register_research_tools,research_tool_definitions};
use litboard_net::{CancelToken,HttpClient,HttpResponse,MockHttpClient};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{LiveDiscoveryClient,ResearchDb,ResearchWork,SharedResearchDb};
use serde_json::{Value,json};
use std::{path::{Path,PathBuf},sync::{Arc,Mutex},time::{SystemTime,UNIX_EPOCH}};

#[path="litmcp_workflows/searches.rs"] mod searches;
#[path="litmcp_workflows/native.rs"] mod native;
#[path="litmcp_workflows/multi.rs"] mod multi;
#[path="litmcp_workflows/fulltext.rs"] mod fulltext;

const OA_KEY:&str="SYNTHETIC_OPENALEX_ACCEPTANCE_KEY";
const WF_KEY:&str="SYNTHETIC_WANFANG_ACCEPTANCE_KEY";
const OPENAIRE:&str="https://api.openaire.eu/graph/v4/research-products";
const CNKI:&str="https://kns.cnki.net/kns8s/search";
const WANFANG:&str="https://s.wanfangdata.com.cn/paper";
const ARXIV:&str="https://export.arxiv.org/api/query";
const PUBMED:&str="https://eutils.ncbi.nlm.nih.gov/entrez/eutils";
const PREPRINTS:&str="https://www.ebi.ac.uk/europepmc/webservices/rest/search";

struct Temp(PathBuf);
impl Temp {
    /// 创建验收测试专用临时目录。
    fn new()->Self{
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path=std::env::temp_dir().join(format!("litboard-litmcp-acceptance-{}-{nanos}-{n}",std::process::id()));
        std::fs::create_dir(&path).unwrap();Self(path)
    }
}
impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}

/// 构造注入传输、服务端点及语义权限的发现客户端。
fn discovery(http:Arc<dyn HttpClient>,semantic:bool)->LiveDiscoveryClient{
    LiveDiscoveryClient::new(http).with_service_keys(OA_KEY,"SYNTHETIC_S2_KEY","SYNTHETIC_ELSEVIER_KEY")
        .with_endpoints("https://api.openalex.org".into(),"https://api.crossref.org".into(),"https://api.semanticscholar.org/graph/v1".into())
        .with_feed_endpoints(ARXIV.into(),PUBMED.into(),PREPRINTS.into())
        .with_cn_endpoints(OPENAIRE.into(),CNKI.into(),WANFANG.into())
        .with_wanfang_key(WF_KEY.into()).with_semantic_access(semantic)
}

struct Harness{registry:ToolRegistry,db:Arc<SharedResearchDb>,cancel:CancelToken,session:String,root:Temp}
impl Harness {
    /// 初始化磁盘调研库、会话及验收工具注册表。
    fn new(client:LiveDiscoveryClient,http:Arc<dyn HttpClient>)->Self{
        let root=Temp::new();
        let db=Arc::new(SharedResearchDb::open(&root.0.join("research")).unwrap());
        let store=SessionStore::at_workspace_root(&root.0.join("sessions"));
        let (entry,_)=store.create("Acceptance","synthetic").unwrap();
        let cancel=CancelToken::new();let mut registry=ToolRegistry::default();
        register_research_tools(&mut registry,ResearchToolDeps{workspace:Arc::new(serde_json::from_value::<WorkspaceSnapshot>(json!({"papers":[{"id":"MAIN_SENTINEL","title":"Private main library sentinel"}]})).unwrap()),
            fulltext:None,research_db:db.clone(),http,discovery:client,graph_slot:Arc::new(Mutex::new(None)),session_store:Some(store),cancel:cancel.clone(),
            web_search:WebSearchConfig{enabled:false,api_key:String::new(),base_url:String::new()}});
        register_download_tools(&mut registry);
        Self{registry,db,cancel,session:entry.id,root}
    }
    /// 创建使用模拟传输的验收环境。
    fn mock(semantic:bool)->(Self,MockHttpClient){
        let http=MockHttpClient::default();let client=Arc::new(http.clone());
        (Self::new(discovery(client.clone(),semantic),client),http)
    }
    /// 以自动权限模式执行验收工具。
    fn call(&self,name:&str,args:Value)->Result<Value,AgentError>{self.call_with_mode(name,args,PermissionMode::Auto,&mut ApprovalLedger::default())}
    /// 按指定权限和审批账本执行验收工具并取实际结果。
    fn call_with_mode(&self,name:&str,args:Value,mode:PermissionMode,approvals:&mut ApprovalLedger)->Result<Value,AgentError>{
        let mut ctx=ToolExecutionContext{session_id:&self.session,turn_id:"turn",call_id:"call",permission_mode:mode,approvals,cancel:&self.cancel};
        match self.registry.execute(name,&args,&mut ctx)?{ToolOutcome::ReadOnly(value)=>Ok(value),_=>panic!("expected committed data")}
    }
    /// 返回验收环境的调研库目录。
    fn dir(&self)->PathBuf{self.root.0.join("research")}
    /// 重新打开磁盘调研库并统计文献数。
    fn count(&self)->usize{ResearchDb::open(&self.dir()).unwrap().stats().unwrap().total}
    /// 重新打开磁盘库读取指定文献。
    fn stored(&self,id:&str)->ResearchWork{ResearchDb::open(&self.dir()).unwrap().get_works(&[id.into()]).unwrap().remove(0)}
    /// 按工具返回的实际文献 ID 查询落库题录。
    fn persisted(&self,result:&Value)->Vec<ResearchWork>{
        result["works"].as_array().unwrap().iter().map(|w|self.stored(w["workId"].as_str().unwrap())).collect()
    }
}

/// 构造指定状态码和 JSON 内容的模拟响应。
fn response(status:u16,body:Value)->HttpResponse{HttpResponse{status,headers:Default::default(),body:body.to_string().into_bytes()}}
/// 将成功 JSON 响应加入模拟传输队列。
fn push(http:&MockHttpClient,body:Value){http.push_response(Ok(response(200,body)));}
/// 构造含题录及倒排摘要的模拟 OpenAlex 记录。
fn oa(id:&str,title:&str,doi:&str)->Value{json!({"id":format!("https://openalex.org/{id}"),"title":title,"doi":doi,"publication_year":2024,"publication_date":"2024-03-02","abstract_inverted_index":{"Evidence":[0],"text":[1]},"type":"article"})}
/// 将模拟题录列表包装成检索响应。
fn results(rows:Vec<Value>)->Value{json!({"results":rows})}
/// 断言调研数据库文件已落盘。
fn assert_stored_file(path:&Path){assert!(path.join("research.db").is_file());}

/// 验证原工具角色的定义、处理器及未支持入口边界。
#[test]
fn all_original_roles_have_model_definition_and_handler_or_explicit_gap(){
    let (h,http)=Harness::mock(false);
    let definitions=research_tool_definitions();
    let names=["search_keyword","search_semantic","search_ids","search_chinese","search_multi","search_wanfang","search_pubscholar","search_cnki","autocomplete","download_pdf","fetch_elsevier_abstracts","library_export","literature_review_prompt","library_stats","graph_analyze","graph_neighbors","graph_visualize","library_query","find_literature","summarize_paper"];
    for name in names{
        assert_eq!(definitions.iter().filter(|d|d.name==name).count(),1,"definition {name}");
        assert!(h.registry.spec_of(name).is_some(),"handler {name}");
    }
    for name in ["cnki_job","library_delete","library_close"]{
        assert!(!definitions.iter().any(|d|d.name==name));assert!(h.registry.spec_of(name).is_none());
    }
    let schema=|name:&str|&definitions.iter().find(|d|d.name==name).unwrap().parameters;
    let required=schema("autocomplete")["required"].as_array().unwrap();
    assert_eq!(required.len(),2);assert!(required.contains(&json!("entity_type")) && required.contains(&json!("query")));
    assert_eq!(schema("search_keyword")["required"],json!([]));
    for name in ["search_semantic","search_ids","search_chinese","search_multi","search_wanfang","search_pubscholar","search_cnki"]{assert_eq!(schema(name)["required"],json!(["query"]));}
    for name in ["search_keyword","search_semantic","search_ids"]{assert_eq!(schema(name)["properties"]["fetch_fulltext"]["default"],false);}
    assert_eq!(schema("search_multi")["properties"]["limit"]["maximum"],50);
    assert_eq!(schema("download_pdf")["properties"]["save_to_project"]["default"],false);
    assert!(h.registry.spec_of("download_pdf").unwrap().policy.is_sensitive);
    assert!(http.recorded_requests().is_empty());assert_eq!(h.count(),0);
}
