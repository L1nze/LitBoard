//! 模型工具注册、调研库隔离、审批导出与 BibTeX 综述流程实测。

use litboard_agent::{ApprovalLedger, PermissionMode, ResearchToolDeps, SessionStore, ToolExecutionContext, ToolOutcome, ToolRegistry, WebSearchConfig, AgentError};
use litboard_agent::{catalog_tools, permissions::ApprovalGrant};
use litboard_net::{CancelToken, MockHttpClient};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{AuthorEntry, LiveDiscoveryClient, ResearchWork, SharedResearchDb};
use serde_json::{Value,json};
use std::path::PathBuf;
use std::sync::{Arc,Mutex};
use std::time::{SystemTime,UNIX_EPOCH};

struct Temp(PathBuf);
impl Temp {
    /// 创建目录工具测试专用临时目录。
    fn new() -> Self {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("litboard-catalog-{}-{nanos}",std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

struct Harness {
    _root: Temp,
    store: SessionStore,
    session: String,
    registry: ToolRegistry,
    cancel: CancelToken,
    http: MockHttpClient,
}

impl Harness {
    /// 初始化隔离调研库、会话存储及目录工具测试环境。
    fn new() -> Self {
        let root = Temp::new();
        let db = Arc::new(SharedResearchDb::open(&root.0.join("research")).unwrap());
        db.with_db_mut(|db| db.upsert_works(&[
            work("W100","Selected A",10,"journal-article"),work("W200","Selected B",42,"doctoral-thesis"),
            work("W300","UNSELECTED RESEARCH SENTINEL",100,"article")
        ]).unwrap());
        let store = SessionStore::at_workspace_root(&root.0.join("sessions"));
        let (entry,_) = store.create("Catalog test","offline").unwrap();
        let http = MockHttpClient::default();
        let cancel = CancelToken::new();
        let mut registry = ToolRegistry::default();
        let workspace: WorkspaceSnapshot = serde_json::from_value(json!({"papers":[{"id":"MAIN1","title":"MAIN LIBRARY SENTINEL"}]})).unwrap();
        catalog_tools::register(&mut registry,&ResearchToolDeps {
            workspace: Arc::new(workspace), fulltext: None, research_db: db,
            discovery: LiveDiscoveryClient::new(Arc::new(http.clone())), http: Arc::new(http.clone()),
            graph_slot: Arc::new(Mutex::new(None)),session_store:Some(store.clone()),
            web_search:WebSearchConfig { enabled:false,api_key:String::new(),base_url:String::new() },cancel:cancel.clone(),
        });
        litboard_agent::session_tools::register_session_file_tools(&mut registry,store.clone());
        Self { _root:root,store,session:entry.id,registry,cancel,http }
    }

    /// 按指定权限和审批记录执行目录工具。
    fn call(&self, name:&str,args:Value,mode:PermissionMode, approvals:&mut ApprovalLedger) -> Result<Value,AgentError> {
        let mut ctx = ToolExecutionContext { session_id:&self.session,turn_id:"turn",call_id:"call",permission_mode:mode,approvals,cancel:&self.cancel };
        match self.registry.execute(name,&args,&mut ctx)? { ToolOutcome::ReadOnly(value)=>Ok(value), _=>panic!("catalog tool must return actual data") }
    }

    /// 授予当前会话调用一次书目导出权限。
    fn grant(&self, approvals: &mut ApprovalLedger) {
        approvals.grant(ApprovalGrant { session_id:self.session.clone(),turn_id:"turn".into(),call_id:"call".into(),tool_name:"library_export".into() });
    }

    /// 统计当前测试会话已登记的附件数。
    fn attachment_count(&self) -> usize { self.store.read(&self.session).unwrap().attachments.len() }
}

/// 构造含特殊字符及指定类型的导出测试题录。
fn work(id:&str,title:&str,cited_by:i64,kind:&str) -> ResearchWork {
    ResearchWork { id:id.into(), title:title.into(), doi:format!("10.1000/{id}"), year:Some(2024), pubdate:"2024-03-01".into(),
        source_name:"Synthetic University".into(), work_type:kind.into(), cited_by, is_oa:true,
        authors:vec![AuthorEntry { name:"Ada Lovelace".into(),orcid:None }],
        abstract_text:"Abstract with \"quote\", \\ slash and }, @misc{not_an_entry}".into(),
        oa_url:"https://example.invalid/a},\nyear = {1900".into(), ..Default::default() }
}

/// 验证目录工具仅操作调研库且综述提示无网络调用。
#[test]
fn model_definitions_execute_research_only_and_review_is_offline() {
    let h = Harness::new();
    let names = catalog_tools::definitions().iter().map(|d| d.name.clone()).collect::<Vec<_>>();
    assert_eq!(names,["library_query","library_stats","library_export","literature_review_prompt"]);
    for name in &names { assert!(!h.registry.spec_of(name).unwrap().policy.is_network); }
    assert!(h.registry.spec_of("library_export").unwrap().policy.is_write);
    assert!(h.registry.spec_of("library_delete").is_none() && h.registry.spec_of("library_close").is_none());
    let mut approvals = ApprovalLedger::default();
    let query = h.call("library_query",json!({"sql":"SELECT id,title FROM works ORDER BY id","limit":2}),PermissionMode::Ask,&mut approvals).unwrap();
    assert_eq!(query["returned"],2);
    assert_eq!(query["nextOffset"],2);
    assert!(!query.to_string().contains("MAIN LIBRARY SENTINEL"));
    assert!(h.call("library_query",json!({"sql":"SELECT 1; SELECT 2"}),PermissionMode::Full,&mut approvals).is_err());
    assert_eq!(h.call("library_stats",json!({}),PermissionMode::Ask,&mut approvals).unwrap()["total"],3);
    let review = h.call("literature_review_prompt",json!({}),PermissionMode::Ask,&mut approvals).unwrap();
    assert!(review["prompt"].as_str().unwrap().contains("\\cite{key}"));
    assert!(review["prompt"].as_str().unwrap().contains("不得编造"));
    assert_eq!(h.attachment_count(),0);
    assert!(h.http.recorded_requests().is_empty());
}

/// 验证审批后导出实际选中文献并登记书目附件。
#[test]
fn export_uses_actual_selected_data_after_approval_and_registers_bibtex() {
    let h = Harness::new();
    let mut approvals = ApprovalLedger::default();
    let args = json!({"work_ids":["W100","W200","W100","absent"],"sort":"cited_by_count:desc","approved":true});
    assert!(matches!(h.call("library_export",args.clone(),PermissionMode::Auto,&mut approvals),Err(AgentError::ApprovalRequired{..})));
    assert_eq!(h.attachment_count(),0);
    h.grant(&mut approvals);
    let result = h.call("library_export",args.clone(),PermissionMode::Auto,&mut approvals).unwrap();
    assert_eq!(result["requestedCount"],4);
    assert_eq!(result["distinctRequestedCount"],3);
    assert_eq!(result["count"],2);
    assert_eq!(result["missing"],json!(["absent"]));
    assert_eq!(result["entries"][0],json!({"workId":"W200","citeKey":"lovelace2024"}));
    assert_eq!(result["entries"][1],json!({"workId":"W100","citeKey":"lovelace2024a"}));
    assert!(!approvals.is_granted(&h.session,"turn","call","library_export"));
    assert_eq!(h.attachment_count(),1);
    assert_bib(&h,&result);
    assert!(matches!(h.call("library_export",args,PermissionMode::Auto,&mut approvals),Err(AgentError::ApprovalRequired{..})));
    assert_eq!(h.attachment_count(),1);
    assert!(h.http.recorded_requests().is_empty());
}

/// 核对书目字段、转义安全性及会话附件读取一致性。
fn assert_bib(h:&Harness,result:&Value) {
    let file = result["file"].as_str().unwrap();
    let (att,path) = h.store.registered_attachment(&h.session,file).unwrap();
    assert_eq!(att.mime,"application/x-bibtex");
    let bib = std::fs::read_to_string(path).unwrap();
    assert!(bib.contains("@phdthesis{lovelace2024,"));
    assert!(bib.contains("school = {Synthetic University}"));
    assert!(bib.contains("@article{lovelace2024a,"));
    assert!(!bib.contains("UNSELECTED RESEARCH SENTINEL"));
    assert!(!bib.contains("MAIN LIBRARY SENTINEL"));
    assert!(bib.contains("\\}") && bib.contains("\\{"));
    assert!(!bib.contains("year = {1900"));
    assert_eq!(litboard_citation::parse_bibtex(&bib).len(),2,"escape field braces without creating extra entries");
    let read = h.call("read_session_file",json!({"file":file}),PermissionMode::Full,&mut ApprovalLedger::default()).unwrap();
    assert_eq!(read["text"].as_str().unwrap(),bib);
}

/// 验证导出拒绝通配、越权参数及取消时不落盘。
#[test]
fn export_rejects_path_override_wildcard_cross_session_and_cancel() {
    let h = Harness::new();
    let mut approvals = ApprovalLedger::default();
    for args in [json!({"work_ids":"*"}),json!({"work_ids":["W100"],"target":"../overwrite.bib"}),json!({"work_ids":["W100"],"path":"C:/outside.bib"}),
        json!({"work_ids":["W100"],"sessionId":"other"}),json!({"work_ids":["W100"],"sort":"random()"}),json!({"work_ids":["unknown"]})] {
        assert!(h.call("library_export",args,PermissionMode::Full,&mut approvals).is_err());
    }
    assert_eq!(h.attachment_count(),0);
    h.cancel.cancel();
    assert!(matches!(h.call("library_export",json!({"work_ids":["W100"]}),PermissionMode::Full,&mut approvals),Err(AgentError::Cancelled)));
    assert_eq!(h.attachment_count(),0);
}

/// 验证重复导出采用唯一附件路径并保留旧文件。
#[test]
fn repeated_exports_get_unique_host_paths_and_no_overwrite() {
    let h = Harness::new();
    let mut approvals = ApprovalLedger::default();
    let args = json!({"work_ids":"W100","cite_key_style":"openalex_id"});
    let first = h.call("library_export",args.clone(),PermissionMode::Full,&mut approvals).unwrap();
    let original = h.store.registered_attachment(&h.session,first["file"].as_str().unwrap()).unwrap().1;
    let bytes = std::fs::read(&original).unwrap();
    assert_eq!(first["entries"][0]["citeKey"],"W100");
    let second = h.call("library_export",json!({"work_ids":"W200"}),PermissionMode::Full,&mut approvals).unwrap();
    assert_ne!(first["file"],second["file"]);
    assert_eq!(std::fs::read(original).unwrap(),bytes);
    assert_eq!(h.attachment_count(),2);
}
