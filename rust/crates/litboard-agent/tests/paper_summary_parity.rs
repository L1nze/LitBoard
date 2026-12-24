//! 真实文档和已存调研正文的精读、兼容读页、游标及来源隔离。

use litboard_agent::{ApprovalLedger, PermissionMode, ResearchToolDeps, ToolExecutionContext, ToolOutcome, ToolRegistry,
    WebSearchConfig, build_local_tool_registry, local_tool_definitions, register_research_tools, research_tool_definitions};
use litboard_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, NetError, SseStream};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use litboard_reader_core::ReaderDocument;
use litboard_reader_epub::{EpubDocument, SampleEpubChapter, build_sample_epub};
use litboard_reader_pdf::PdfDocument;
use litboard_research::{LiveDiscoveryClient, ResearchWork, SharedResearchDb};
use litboard_search::{FulltextEntry, FulltextStore, SharedFulltextStore};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};

struct NoNetwork;
impl HttpClient for NoNetwork {
    /// 禁止本地精读测试发起普通网络请求。
    fn send(&self, _: &HttpRequest, _: &CancelToken) -> Result<HttpResponse, NetError> { panic!("精读不应发送网络请求") }
    /// 禁止本地精读测试发起流式网络请求。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> { panic!("精读不应发送流式请求") }
}

struct Temp(PathBuf);
impl Temp {
    /// 创建独立精读测试临时目录。
    fn new() -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!("litboard-summary-{}-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(), SEQ.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}
impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// 构造带指定附件的正式库测试文献快照。
fn paper(attachments: &[(&str, &str, &Path)]) -> PaperSnapshot {
    let mut p: PaperSnapshot = serde_json::from_value(json!({"id":"p", "title":"Synthetic paper", "lastReadAt":123,
        "abstract":"Only abstract evidence", "notes":"Personal note, not body"})).unwrap();
    for (id, kind, path) in attachments {
        p.attachments.push(serde_json::from_value(json!({"id":id,"kind":kind,"path":path,"fileName":path.file_name().unwrap().to_string_lossy()})).unwrap());
    }
    p
}

/// 注册使用本地附件和隔离调研库的精读工具。
fn registry(p: PaperSnapshot, ft: Option<Arc<SharedFulltextStore>>, db: Arc<SharedResearchDb>) -> ToolRegistry {
    let ws: WorkspaceSnapshot = serde_json::from_value(json!({"papers":[p]})).unwrap();
    let ws = Arc::new(ws);
    let mut reg = build_local_tool_registry(ws.clone(), ft.clone());
    let http: Arc<dyn HttpClient> = Arc::new(NoNetwork);
    register_research_tools(&mut reg, ResearchToolDeps { workspace:ws,fulltext:ft,research_db:db,http:http.clone(),
        discovery:LiveDiscoveryClient::new(http),graph_slot:Arc::new(Mutex::new(None)),session_store:None,cancel:CancelToken::new(),
        web_search:WebSearchConfig { enabled:false,api_key:String::new(),base_url:String::new() }});
    reg
}

/// 创建空白内存调研库。
fn empty_db() -> Arc<SharedResearchDb> { Arc::new(SharedResearchDb::open_in_memory().unwrap()) }

/// 以自动权限模式执行指定精读工具。
fn execute(reg: &ToolRegistry, tool: &str, args: &Value) -> Result<Value, litboard_agent::AgentError> {
    let cancel = CancelToken::new();
    let mut ledger = ApprovalLedger::default();
    let mut ctx = ToolExecutionContext { session_id:"s",turn_id:"t",call_id:"c",permission_mode:PermissionMode::Auto,approvals:&mut ledger,cancel:&cancel };
    match reg.execute(tool, args, &mut ctx)? { ToolOutcome::ReadOnly(v) => Ok(v), _ => panic!("expected read only") }
}

/// 读取精读工具结果并检查输出字符预算。
fn read(reg: &ToolRegistry, tool: &str, args: Value) -> Value {
    let value = execute(reg, tool, &args).unwrap();
    assert!(value.to_string().chars().count() <= 12_000);
    value
}

/// 连续跟随真实 nextCall 或纯字符游标，逐字重建原文。
fn read_all(reg: &ToolRegistry, mut args: Value, offsets_only: bool) -> String {
    let mut actual = String::new();
    for _ in 0..100 {
        let value = read(reg, "summarize_paper", args.clone());
        assert_eq!(value["offset"], actual.chars().count());
        actual.push_str(value["text"].as_str().unwrap());
        assert_eq!(value["end_offset"], actual.chars().count());
        if value["complete"] == true {
            assert!(value["next_offset"].is_null());
            assert_eq!(value["total_chars"], actual.chars().count());
            return actual;
        }
        assert!(value["next_offset"].as_u64().unwrap() > value["offset"].as_u64().unwrap());
        args = if offsets_only { args["offset"] = value["next_offset"].clone(); args } else { value["nextCall"].clone() };
    }
    panic!("未读到真实末尾");
}

/// 生成含长文本与后续物理页的测试 PDF。
fn pdf_with_long_pages() -> Vec<u8> {
    let lines: Vec<_> = (0..45).map(|i| format!("Line {i:02} {}", "methods and results \\\" ".repeat(12))).collect();
    let refs: Vec<_> = lines.iter().map(String::as_str).collect();
    let mut pages = vec![SamplePageSpec::new(3000., 2000., &refs)];
    for _ in 0..9 { pages.push(SamplePageSpec::new(600.,800., &["Additional physical page"])); }
    build_sample_pdf("Long synthetic PDF", &pages, &[])
}

/// 验证长 PDF 双游标续读无漏字重字，来源变化时报错。
#[test]
fn true_long_pdf_continues_without_losing_or_repeating_characters() {
    let root = Temp::new();
    let path = root.0.join("long.pdf");
    let bytes = pdf_with_long_pages();
    std::fs::write(&path, &bytes).unwrap();
    let doc = PdfDocument::open(&bytes).unwrap();
    let expected: String = (0..doc.page_count()).map(|page|doc.page_plain_text(page).unwrap()).collect();
    assert!(expected.chars().count() > 5000);
    let reg = registry(paper(&[("pdf","pdf",&path)]),None,empty_db());
    let first = read(&reg,"summarize_paper",json!({"paperId":"p","maxChars":10000}));
    assert_eq!(first["nextFrom"],1); assert!(first["nextFromChar"].as_u64().unwrap() > 0);
    assert!(!first["complete"].as_bool().unwrap());
    assert_eq!(read_all(&reg,json!({"paperId":"p","maxChars":10000}),false),expected);
    assert_eq!(read_all(&reg,json!({"paperId":"p","maxChars":10000,"offset":0}),true),expected);
    drop(doc);
    std::fs::remove_file(&path).unwrap();
    assert!(execute(&reg,"summarize_paper",&first["nextCall"]).is_err(), "失去原正文后不能用旧游标续读摘要");
}

/// 验证 EPUB 字符续读无损且新旧读页工具兼容。
#[test]
fn epub_unicode_windows_and_compatibility_tool_names() {
    let root = Temp::new();
    let path = root.0.join("book.epub");
    let chapter = format!("<p>{}</p>", "传感器 &quot;结果&quot; \\ 💡 ".repeat(900));
    let bytes = build_sample_epub("Book", &[SampleEpubChapter::new("ch1","Chapter 1",&chapter,""),SampleEpubChapter::new("ch2","Chapter 2","<p>Last chapter</p>","")]);
    std::fs::write(&path,&bytes).unwrap();
    let doc = EpubDocument::open(&bytes).unwrap();
    let expected: String = (0..doc.page_count()).map(|i|doc.page_plain_text(i).unwrap()).collect();
    let reg = registry(paper(&[("epub","epub",&path)]),None,empty_db());
    assert_eq!(read_all(&reg,json!({"paperId":"p","attachmentId":"epub","offset":0,"length":10000}),true),expected);
    let meta=read(&reg,"get_paper",json!({"paperId":"p"}));
    assert_eq!(meta["id"],"p"); assert_eq!(meta["lastReadAt"],123); assert_eq!(meta["attachments"][0]["id"],"epub");
    let legacy=read(&reg,"read_pdf_pages",json!({"paperId":"p","from":2,"to":2}));
    let modern=read(&reg,"read_paper_fulltext",json!({"paperId":"p","fromPage":2,"toPage":2}));
    assert_eq!(legacy,modern); assert_eq!(legacy["pages"][0]["text"],doc.page_plain_text(1).unwrap());
    for name in ["get_paper", "get_paper_detail", "read_pdf_pages", "read_paper_fulltext"] { assert!(local_tool_definitions().iter().any(|d|d.name==name)); }
    let schema = research_tool_definitions().into_iter().find(|d|d.name=="summarize_paper").unwrap();
    assert!(schema.parameters["properties"]["offset"].is_object());
}

/// 创建含指定文件指纹的内存文字识别索引。
fn ocr_store(fingerprint: &str) -> Arc<SharedFulltextStore> {
    let ft=FulltextStore::open_in_memory().unwrap();
    ft.put(&FulltextEntry {paper_id:"p".into(),attachment_id:"scan".into(),fingerprint:fingerprint.into(),method:"ocr".into(),pages:vec!["识别正文 OCR Results".into(),"Second OCR page".into()],updated_at:1}).unwrap();
    Arc::new(SharedFulltextStore::new(ft))
}

/// 验证扫描 PDF 仅采用匹配指纹的识别缓存并报告缺页。
#[test]
fn scanned_pdf_uses_only_fingerprint_matched_ocr_and_reports_gaps() {
    let root=Temp::new();
    let path=root.0.join("scan.pdf");
    let bytes=build_sample_pdf("Scan", &[SamplePageSpec::new(400.,300.,&[]),SamplePageSpec::new(400.,300.,&[])],&[]);
    std::fs::write(&path,&bytes).unwrap();
    let doc=PdfDocument::open(&bytes).unwrap();
    let p=paper(&[("scan","pdf",&path)]);
    let reg=registry(p.clone(),Some(ocr_store(doc.fingerprint())),empty_db());
    let actual=read(&reg,"summarize_paper",json!({"paperId":"p"}));
    assert_eq!(actual["method"],"ocr"); assert_eq!(actual["text"],"识别正文 OCR ResultsSecond OCR page");
    assert_eq!(actual["complete"],true);
    let stale=registry(p,Some(ocr_store("stale-fingerprint")),empty_db());
    let missing=read(&stale,"summarize_paper",json!({"paperId":"p"}));
    assert_eq!(missing["complete"],false); assert_eq!(missing["abstract_only"],true);
    assert_eq!(missing["missingPagesThroughWindow"],2); assert_eq!(missing["full_text_read_in_call"],false);
    assert_eq!(missing["text"],"");
}

/// 验证页数限制及空白页正确反映全文未完整读取。
#[test]
fn page_limit_and_empty_page_do_not_claim_complete_full_text() {
    let root=Temp::new(); let path=root.0.join("partial.pdf");
    let mut pages=vec![SamplePageSpec::new(400.,300., &["First page"]), SamplePageSpec::new(400.,300.,&[])];
    for _ in 2..10 { pages.push(SamplePageSpec::new(400.,300.,&["Later page"])); }
    std::fs::write(&path,build_sample_pdf("Partial",&pages,&[])).unwrap();
    let reg=registry(paper(&[("pdf","pdf",&path)]),None,empty_db());
    let first=read(&reg,"summarize_paper",json!({"paperId":"p"}));
    assert_eq!(first["pages"].as_array().unwrap().len(),8); assert_eq!(first["nextFrom"],9);
    let last=read(&reg,"summarize_paper",first["nextCall"].clone());
    assert_eq!(last["to"],10); assert_eq!(last["missingPagesThroughWindow"],1);
    assert_eq!(last["end_of_source"],true); assert_eq!(last["complete"],false);
    assert_eq!(last["full_text_read_in_call"],false); assert!(last["nextCall"].is_null());
}

/// 验证调研正文偏移无损续读并区分摘要读完状态。
#[test]
fn research_offsets_are_lossless_and_abstract_completion_is_distinct() {
    let db=empty_db();
    let long="Methods\n传感器\t\"quote\"\\\n".repeat(1200);
    db.with_db_mut(|d| { d.upsert_works(&[ResearchWork{id:"W123".into(),title:"Stored".into(),abstract_text:"Short abstract".into(),..Default::default()},
        ResearchWork{id:"W456".into(),title:"Abstract".into(),abstract_text:"Only abstract".into(),..Default::default()},ResearchWork{id:"W789".into(),title:"No evidence".into(),..Default::default()}]).unwrap(); d.upsert_fulltext("W123",&long).unwrap(); });
    let reg=registry(paper(&[]),None,db);
    assert_eq!(read_all(&reg,json!({"work_id":"https://openalex.org/W123","offset":0,"length":10000,"fetch_fulltext":true}),true),long);
    let eof=read(&reg,"summarize_paper",json!({"workId":"W123","offset":long.chars().count()}));
    assert_eq!(eof["text"],""); assert_eq!(eof["complete"],true);
    let abs=read(&reg,"summarize_paper",json!({"workId":"W456","fetch_fulltext":true}));
    assert_eq!(abs["source"],"abstract"); assert_eq!(abs["abstract_only"],true); assert_eq!(abs["full_text_read_in_call"],false);
    assert_eq!(abs["fetch"]["status"],"not_performed");
    let empty=read(&reg,"summarize_paper",json!({"workId":"W789"}));
    assert_eq!(empty["source"],"none"); assert_eq!(empty["complete"],false);
    for offset in [json!(-1),json!(long.chars().count()+1)] { assert!(execute(&reg,"summarize_paper",&json!({"workId":"W123","offset":offset})).is_err()); }
}

/// 验证显式缺失附件不会改读其他附件或索引正文。
#[test]
fn explicit_attachment_never_falls_back_to_another_attachment() {
    let root=Temp::new();
    let main=root.0.join("main.pdf"); let missing=root.0.join("missing.pdf");
    std::fs::write(&main,build_sample_pdf("Main", &[SamplePageSpec::new(400.,300.,&["MAIN BODY ONLY"])],&[])).unwrap();
    let ft=FulltextStore::open_in_memory().unwrap();
    for id in ["main", ""] { ft.put(&FulltextEntry{paper_id:"p".into(),attachment_id:id.into(),fingerprint:"legacy".into(),method:"pdf".into(),pages:vec!["WRONG INDEX".into()],updated_at:1}).unwrap(); }
    let reg=registry(paper(&[("main","pdf",&main),("supp","pdf",&missing)]),Some(Arc::new(SharedFulltextStore::new(ft))),empty_db());
    for tool in ["summarize_paper","read_pdf_pages","read_paper_fulltext"] {
        let value=read(&reg,tool,json!({"paperId":"p","attachmentId":"supp"}));
        assert_eq!(value["abstract_only"],true);
        assert!(!value.to_string().contains("WRONG INDEX")); assert!(!value.to_string().contains("MAIN BODY ONLY"));
        assert!(execute(&reg,tool,&json!({"paperId":"p","attachmentId":"../arbitrary.pdf"})).is_err());
    }
    let from=read(&reg,"summarize_paper",json!({"paperId":"p"}));
    assert_eq!(from["attachmentId"],"main"); assert!(from["text"].as_str().unwrap().contains("MAIN BODY ONLY"));
    assert!(execute(&reg,"summarize_paper",&json!({"paperId":"p","from":99})).is_err());
}

/// 128 页末尾重复读取只复用同一文件的边界，文件变动后重算。
#[test]
fn repeated_read_uses_verified_boundaries_not_old_text() {
    use std::time::Instant;
    let root = Temp::new();
    let path = root.0.join("repeat.pdf");
    let lines=["Long paragraph documenting sample preparation and analysis.";12];
    let mut pages=vec![SamplePageSpec::new(600.,800., &lines);128];
    std::fs::write(&path,build_sample_pdf("Repeat",&pages,&[])).unwrap();
    let reg=registry(paper(&[("pdf","pdf",&path)]), None, empty_db());
    let args=json!({"paperId":"p","fromPage":128,"maxChars":512});
    let now=Instant::now();
    let first=read(&reg,"summarize_paper",args.clone());
    let cold=now.elapsed();
    let now=Instant::now();
    for _ in 0..5 {assert_eq!(read(&reg,"summarize_paper",args.clone()),first);}
    eprintln!("128 pages first={cold:?} repeated={:?}",now.elapsed()/5);
    pages[0]=SamplePageSpec::new(600.,800., &["Short"]);
    pages[127]=SamplePageSpec::new(600.,800., &["Modified"]);
    std::fs::write(&path,build_sample_pdf("Repeat",&pages,&[])).unwrap();
    let fresh=read(&reg,"summarize_paper",args);
    assert_eq!(fresh["text"],"Modified");
    assert!(fresh["offset"].as_u64().unwrap()<first["offset"].as_u64().unwrap());
}
