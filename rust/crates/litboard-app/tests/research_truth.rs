//! 经真实左栏动作和 AI 工具注册核验引用证据与物理页码。
use litboard_app::AppState;
use litboard_agent::{ApprovalLedger,PermissionMode,ToolRegistry,ToolExecutionContext,ToolOutcome,
    WebSearchConfig,ResearchToolDeps,build_local_tool_registry,register_research_tools};
use litboard_net::{CancelToken,MockHttpClient};
use litboard_research::{SharedResearchDb,LiveDiscoveryClient,ResearchWork};
use litboard_ui::{GovAction,IntegrationAction,UiAction};
use litboard_pdf_sys::{SamplePageSpec,build_sample_pdf};
use litboard_search::{FulltextEntry,FulltextStore,SharedFulltextStore};
use std::sync::{Arc,Mutex};
use std::path::Path;
use serde_json::{json,Value};

/// 原复现的三篇无引用文献保留孤立节点。
#[test]
fn no_references_open_graph_has_no_edges() {
    let tmp=tempfile::tempdir().unwrap();
    let mut s=AppState::open_library(tmp.path(),tmp.path()).unwrap();
    s.dispatch(UiAction::SubmitPasteBibtex(
        "@article{a,title={Polar snow cover},year={2024}}\n@article{b,title={Ancient poetry},year={1981}}\n@article{c,title={Radio circuits},year={2011}}".into()));
    assert_eq!(s.view.visible_papers.len(),3);
    s.dispatch(UiAction::Integration(IntegrationAction::OpenCitationGraph));
    let g=&s.view.integrations.graph;
    assert_eq!(g.nodes.len(),3);
    assert_eq!(g.edges.len(),0);
    assert!(g.status_text.contains("无已验证"));
}

/// 目录范围及人工关联不能推导引用边。
#[test]
fn folder_graph_does_not_turn_related_papers_into_refs() {
    let tmp=tempfile::tempdir().unwrap();
    let mut s=AppState::open_library(tmp.path(),tmp.path()).unwrap();
    s.dispatch(UiAction::CreateFolder{name:"PINN".into(),parent_id:String::new()});
    let folder=s.view.folders.iter().find(|f|f.name=="PINN").unwrap().id.clone();
    s.dispatch(UiAction::SelectFolder(Some(folder.clone())));
    s.dispatch(UiAction::SubmitPasteBibtex("@article{a,title={Graph Alpha},year={2020}}\n@article{b,title={Graph Beta},year={2021}}".into()));
    assert_eq!(s.view.visible_papers.len(),2);
    let (a,b)=(s.view.visible_papers[0].id.clone(),s.view.visible_papers[1].id.clone());
    s.dispatch(UiAction::Governance(GovAction::LinkRelatedPaper{source_id:a,target_id:b}));
    s.dispatch(UiAction::SelectFolder(None));
    s.dispatch(UiAction::SubmitPasteBibtex("@article{c,title={Outside scope},year={2021}}".into()));
    s.dispatch(UiAction::Integration(IntegrationAction::OpenCitationGraphForFolder(folder)));
    assert_eq!(s.view.integrations.graph.nodes.len(),2);
    assert!(s.view.integrations.graph.edges.is_empty());
    assert!(s.view.integrations.graph.nodes.iter().all(|n| n.title!="Outside scope"));
}

/// 可靠 DOI 匹配双向真实引用并支持重建及安全导出。
#[test]
fn real_citations_by_identity_and_export() {
    let tmp=tempfile::tempdir().unwrap();
    let mut s=AppState::open_library(tmp.path(),tmp.path()).unwrap();
    s.dispatch(UiAction::SubmitPasteBibtex("@article{a,title={Alpha},doi={10.1234/a}}\n@article{b,title={Beta},doi={10.1234/b}}".into()));
    let rows=[work("W901","10.1234/a","Alpha </script><script>unexpected()</script>","https://openalex.org/W902"),work("W902","10.1234/b","Beta","doi:10.1234/a")];
    s.research_db.as_ref().unwrap().with_db_mut(|d| d.upsert_works(&rows)).unwrap();
    let id=s.view.visible_papers.iter().find(|p| p.title=="Alpha").unwrap().id.as_str().to_owned();
    s.dispatch(UiAction::Integration(IntegrationAction::OpenCitationGraphForPapers(vec![id])));
    s.dispatch(UiAction::Integration(IntegrationAction::RebuildCitationGraph{depth:0,max_nodes:20}));
    assert_eq!(s.view.integrations.graph.nodes.len(),1);
    assert!(s.view.integrations.graph.edges.is_empty());
    s.dispatch(UiAction::Integration(IntegrationAction::RebuildCitationGraph{depth:1,max_nodes:20}));
    assert_two_directions(&s);
    let html=tmp.path().join("graph.html");
    s.dispatch(UiAction::Integration(IntegrationAction::ExportGraphHtmlTo(html.to_string_lossy().into_owned())));
    let html=std::fs::read_to_string(html).unwrap();
    assert!(html.contains(r"\u003c/script>\u003cscript>unexpected()"));
    assert_eq!(html.matches("</script>").count(),1);
    assert!(html.contains("marker-end"));
    assert!(!html.contains("https://cdn"));
}

/// 发现面板沿已存引用扩展并导出当前研究图。
#[test]
fn discovery_graph_uses_stored_multi_hop_refs_and_exports() {
    use litboard_ui::research_view::Action;
    let tmp=tempfile::tempdir().unwrap();
    let mut s=AppState::open_library(tmp.path(),tmp.path()).unwrap();
    let rows=[work("W910","10.1234/alpha","Alpha seed","W911"),work("W911","10.1234/beta","Beta neighbor","W912"),
        ResearchWork{id:"W912".into(),title:"Gamma neighbor".into(),..Default::default()}];
    s.research_db.as_ref().unwrap().with_db_mut(|d|d.upsert_works(&rows)).unwrap();
    s.view.integrations.discovery.source="local".into();
    s.view.integrations.discovery.query="Alpha seed".into();
    s.dispatch(UiAction::Discovery(Action::Search));
    assert_eq!(s.view.integrations.discovery.rows.len(),1);
    s.dispatch(UiAction::Discovery(Action::OpenCitationGraph(0)));
    assert!(s.view.graph_view.open);
    assert_eq!(s.view.graph_view.nodes.len(),3);
    assert_eq!(s.view.graph_view.edges.len(),2);
    let path=tmp.path().join("discovery.html");
    s.dispatch(UiAction::Integration(IntegrationAction::ExportGraphHtmlTo(path.to_string_lossy().into_owned())));
    let html=std::fs::read_to_string(path).unwrap();
    assert!(html.contains("Gamma neighbor"));
    assert!(html.contains("A → B 表示 A 引用 B"));
}

/// 两个端点都来自调研库引用，不借用主库关系。
fn assert_two_directions(s:&AppState) {
    let g=&s.view.integrations.graph;
    assert_eq!(g.nodes.len(),2);
    let edges=g.edges.iter().map(|e|(g.nodes[e.from_idx].id.as_str(),g.nodes[e.to_idx].id.as_str())).collect::<std::collections::HashSet<_>>();
    assert_eq!(edges,std::collections::HashSet::from([("W901","W902"),("W902","W901")]));
}

/// 构造可靠外部身份与真实引用夹具。
fn work(id:&str,doi:&str,title:&str,reference:&str)->ResearchWork {
    ResearchWork{id:id.into(),doi:doi.into(),title:title.into(),refs:vec![reference.into()],..Default::default()}
}

/// 将两份合成 PDF 及索引交给真实注册表。
fn tools(root:&Path)->(ToolRegistry,MockHttpClient) {
    let ft=FulltextStore::open_in_memory().unwrap();
    let attachments=[attachment(root,&ft,"a",["FirstParagraph","SecondParagraph"]),attachment(root,&ft,"b",["SupplementFirst","SecondParagraph supplement"])];
    let anns:Vec<_>=(0..52).map(|i|json!({"type":"highlight","id":format!("ann{i}"),"color":"#eeee22",
        "text":format!("Excerpt {i}"),"attachmentId":if i%2==0 {"a"} else {"b"},"position":{"pageIndex":i%2,"rects":[]},"createdAt":1,"updatedAt":2})).collect();
    let ws=Arc::new(serde_json::from_value(json!({"papers":[{"id":"p","title":"Paper","folderIds":["f"],"attachments":attachments,"pdfAnnotations":anns},{"id":"other","title":"Other"}],"folders":[{"id":"f","name":"PINN"}]})).unwrap());
    registry(ws,ft)
}

/// 挂接工作区及全文索引至实际工具注册表。
fn registry(ws:Arc<litboard_model::WorkspaceSnapshot>,ft:FulltextStore)->(ToolRegistry,MockHttpClient) {
    let full=Some(Arc::new(SharedFulltextStore::new(ft)));
    let mut reg=build_local_tool_registry(Arc::clone(&ws),full.clone());
    let http=MockHttpClient::default();
    register_research_tools(&mut reg,ResearchToolDeps{workspace:ws,fulltext:full,
        research_db:Arc::new(SharedResearchDb::open_in_memory().unwrap()),http:Arc::new(http.clone()),
        discovery:LiveDiscoveryClient::new(Arc::new(http.clone())),graph_slot:Arc::new(Mutex::new(None)),
        session_store:None,cancel:CancelToken::new(),
        web_search:WebSearchConfig{enabled:false,api_key:String::new(),base_url:String::new()}});
    (reg,http)
}

/// 创建不同附件的两页文字及对应索引。
fn attachment(root:&Path,ft:&FulltextStore,id:&str,text:[&str;2])->Value {
    let pdf=root.join(format!("{id}.pdf"));
    let pages=text.map(|s|SamplePageSpec::new(420.,640.,&[s]));
    std::fs::write(&pdf,build_sample_pdf("Book",&pages,&[])).unwrap();
    ft.put(&FulltextEntry{paper_id:"p".into(),attachment_id:id.into(),fingerprint:String::new(),
        method:"pdf".into(),pages:text.map(str::to_owned).to_vec(),updated_at:1}).unwrap();
    json!({"id":id,"kind":"pdf","fileName":format!("{id}.pdf"),"path":pdf})
}

/// 通过真实工具注册表执行只读调用。
fn query(reg:&ToolRegistry,name:&str,args:Value)->Value {
    let mut approvals=ApprovalLedger::default();
    let cancel=CancelToken::new();
    let mut ctx=ToolExecutionContext{session_id:"s",turn_id:"t",call_id:"c",permission_mode:PermissionMode::Auto,approvals:&mut approvals,cancel:&cancel};
    match reg.execute(name,&args,&mut ctx).unwrap(){ ToolOutcome::ReadOnly(v)=>v,_=>panic!("unexpected write") }
}

/// 全文搜索一基页码及附件身份能精确回读。
#[test]
fn fulltext_hits_can_read_correct_attachment_page() {
    let tmp=tempfile::tempdir().unwrap();
    let (reg,http)=tools(tmp.path());
    let first=query(&reg,"fulltext_search",json!({"query":"SecondParagraph","limit":1}));
    assert_eq!(first["total"],2);
    assert_eq!(first["nextOffset"],1);
    assert_eq!(first["truncated"],true);
    let second=query(&reg,"fulltext_search",json!({"query":"SecondParagraph","offset":1,"limit":1}));
    for hit in [&first["hits"][0],&second["hits"][0]] {
        assert_eq!(hit["pages"],json!([2]));
        assert_eq!(hit["snippets"][0]["page"],2);
        let text=read_hit(&reg,hit,&hit["pages"][0]);
        assert!(text.contains("SecondParagraph"));
        assert_eq!(text.contains("supplement"),hit["attachmentId"]=="b");
    }
    assert_eq!(second["nextOffset"],Value::Null);
    assert!(http.recorded_requests().is_empty());
}

/// 命中页超过上限时续取页窗口仍为一基。
#[test]
fn fulltext_page_windows_keep_offsets_and_snippets() {
    let ft=FulltextStore::open_in_memory().unwrap();
    ft.put(&FulltextEntry{paper_id:"long".into(),attachment_id:"pages".into(),fingerprint:String::new(),method:"pdf".into(),pages:vec!["Common text".into();201],updated_at:1}).unwrap();
    let ws=Arc::new(serde_json::from_value(json!({"papers":[{"id":"long","title":"Long indexed paper"}]})).unwrap());
    let (reg,http)=registry(ws,ft);
    let first=query(&reg,"fulltext_search",json!({"query":"Common text"}));
    let hit=&first["hits"][0];
    assert_eq!(hit["count"],201);
    assert_eq!(hit["pages"].as_array().unwrap().len(),200);
    assert_eq!(hit["pages"][0],1);
    assert_eq!(hit["nextPageOffset"],200);
    assert_eq!(first["truncated"],true);
    let last=query(&reg,"fulltext_search",json!({"query":"Common text","offset":hit["hitOffset"],"limit":1,"pageOffset":hit["nextPageOffset"]}));
    assert_eq!(last["hits"][0]["pages"],json!([201]));
    assert_eq!(last["hits"][0]["snippets"][0]["page"],201);
    assert_eq!(last["truncated"],false);
    assert!(http.recorded_requests().is_empty());
}

/// 批注身份和分页与读页一致，目录筛选有效。
#[test]
fn annotation_pagination_and_folder_scope() {
    let tmp=tempfile::tempdir().unwrap();
    let (reg,http)=tools(tmp.path());
    let first=query(&reg,"list_pdf_annotations",json!({"paperId":"p"}));
    assert_eq!(first["total"],52);
    let ann=&first["annotations"][1];
    assert_eq!(ann["id"],"ann1");
    assert_eq!(ann["attachmentId"],"b");
    assert_eq!(ann["page"],2);
    assert!(read_hit(&reg,ann,&ann["page"]).contains("supplement"));
    let offset=first["nextOffset"].as_u64().unwrap();
    let rest=query(&reg,"list_pdf_annotations",json!({"paperId":"p","offset":offset}));
    assert_eq!(rest["annotations"][0]["id"],format!("ann{offset}"));
    assert_eq!(rest["count"].as_u64().unwrap()+offset,52);
    assert_eq!(rest["truncated"],false);
    let scope=query(&reg,"search_library",json!({"folder":"PINN"}));
    assert_eq!(scope["totalReturned"],1);
    assert_eq!(scope["papers"][0]["paperId"],"p");
    assert!(query(&reg,"search_library",json!({"folder":"missing"}))["knownFolders"].as_array().unwrap().contains(&json!("PINN")));
    assert!(http.recorded_requests().is_empty());
}

/// 按工具返回的附件与页码重新读原件。
fn read_hit(reg:&ToolRegistry,hit:&Value,page:&Value)->String {
    let result=query(reg,"read_pdf_pages",json!({"paperId":hit["paperId"],"attachmentId":hit["attachmentId"],"from":page,"to":page}));
    result["pages"][0]["text"].as_str().unwrap().to_owned()
}
