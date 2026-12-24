//! 正文获取走真实工具审批、共享 PDF 候选链路及隔离调研库。

use litboard_agent::{AgentError, AgentRunEvent, AgentRuntime, AgentRuntimeConfig, AgentToolSet, ApiDialect,
    ApprovalGrant, ApprovalLedger, ChatMessage, PermissionMode, ProviderConfig, RequestBudget, ResearchToolDeps,
    RetryPolicy, ToolExecutionContext, ToolOutcome, ToolRegistry, WebSearchConfig, register_research_tools,
    research_tool_definitions};
use litboard_net::{CancelToken, HttpClient, HttpMethod, HttpRequest, HttpResponse, MockClock, MockHttpClient, NetError, SseStream};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_protocol::WorkspaceSnapshot;
use litboard_reader_core::ReaderDocument;
use litboard_reader_pdf::PdfDocument;
use litboard_research::{LiveDiscoveryClient, ResearchDb, ResearchWork, SharedResearchDb, WorkQuery,
    acquisition::PdfAccess, discovery_live::MAX_CACHED_CHARS};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}};

const ID: &str = "W128934";
const OA: &str = "https://repository.example/paper.pdf";

type OnRequest = Box<dyn Fn(&CancelToken) + Send + Sync>;
struct SingleHop {
    calls: AtomicUsize,
    pdf: Vec<u8>,
    on_request: OnRequest,
}

impl HttpClient for SingleHop {
    /// 模拟单次 PDF 获取并执行请求期间的测试回调。
    fn send(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        assert_eq!(req.method, HttpMethod::Get);
        assert!(!req.url.contains("content.openalex.org"));
        self.calls.fetch_add(1, Ordering::Relaxed);
        (self.on_request)(cancel);
        let ok = req.url == OA && !self.pdf.is_empty();
        Ok(HttpResponse { status: if ok { 200 } else { 404 }, headers: Default::default(),
            body: if ok { self.pdf.clone() } else { Vec::new() } })
    }
    /// 禁止正文获取测试进行上传或流式请求。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> { panic!("no upload or streaming") }
}

struct Temp(PathBuf);
impl Temp {
    /// 为正文获取测试创建独立临时目录。
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("litboard-pdf-fetch-{}-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(), SEQ.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// 构造含开放获取地址及摘要的调研文献。
fn work() -> ResearchWork {
    ResearchWork { id: ID.into(), title: "Mock paper title".into(), doi: "10.1234/example".into(),
        oa_url: OA.into(), abstract_text: "Abstract fallback".into(), ..Default::default() }
}

struct Fixture {
    reg: ToolRegistry,
    db: Arc<SharedResearchDb>,
    http: Arc<SingleHop>,
    discovery: LiveDiscoveryClient,
    cancel: CancelToken,
    _root: Temp,
}

impl Fixture {
    /// 创建临时目录并初始化正文获取测试环境。
    fn new(pdf: Vec<u8>, enabled: bool, on_request: impl Fn(&CancelToken) + Send + Sync + 'static) -> Self {
        let root = Temp::new();
        Self::at(root, pdf, enabled, on_request)
    }
    /// 在指定临时目录初始化调研库和可控下载传输。
    fn at(root: Temp, pdf: Vec<u8>, enabled: bool, on_request: impl Fn(&CancelToken) + Send + Sync + 'static) -> Self {
        Self::seeded(root, work(), pdf, enabled, on_request)
    }

    /// 在请求开始前写入指定的合成题录。
    fn seeded(root: Temp, seed: ResearchWork, pdf: Vec<u8>, enabled: bool, on_request: impl Fn(&CancelToken) + Send + Sync + 'static) -> Self {
        let db = Arc::new(SharedResearchDb::open(&root.0).unwrap());
        db.with_db_mut(|d| d.upsert_works(&[seed]).unwrap());
        let http = Arc::new(SingleHop { calls: AtomicUsize::new(0), pdf, on_request: Box::new(on_request) });
        let client: Arc<dyn HttpClient> = http.clone();
        let mut discovery = LiveDiscoveryClient::new(client.clone());
        if enabled { discovery = discovery.with_pdf_fetch(client.clone(), PdfAccess::default()); }
        let cancel = CancelToken::new();
        let mut reg = ToolRegistry::default();
        register_research_tools(&mut reg, ResearchToolDeps {
            workspace: Arc::new(serde_json::from_value::<WorkspaceSnapshot>(json!({})).unwrap()), fulltext: None,
            research_db: db.clone(), http: client, discovery: discovery.clone(), graph_slot: Arc::new(Mutex::new(None)),
            session_store: None, cancel: cancel.clone(), web_search: WebSearchConfig { enabled: false, api_key: String::new(), base_url: String::new() },
        });
        Self { reg, db, http, discovery, cancel, _root: root }
    }
    /// 按指定权限和审批账本执行文献精读工具。
    fn run(&self, args: Value, mode: PermissionMode, ledger: &mut ApprovalLedger) -> Result<Value, AgentError> {
        let mut ctx = ToolExecutionContext { session_id: "s", turn_id: "t", call_id: "c", permission_mode: mode, approvals: ledger, cancel: &self.cancel };
        match self.reg.execute("summarize_paper", &args, &mut ctx)? {
            ToolOutcome::ReadOnly(value) => Ok(value),
            _ => panic!("expected data"),
        }
    }
    /// 以完整权限请求获取缺失的调研正文。
    fn fetch(&self) -> Result<Value, AgentError> { self.run(request(), PermissionMode::Full, &mut ApprovalLedger::default()) }
    /// 返回模拟 PDF 获取请求的累计次数。
    fn calls(&self) -> usize { self.http.calls.load(Ordering::Relaxed) }
    /// 读取测试调研库已缓存的正文窗口。
    fn text(&self) -> Option<String> {
        self.db.with_db(|d| d.get_fulltext_window(ID, 0, 20_000).unwrap().map(|w| w.text))
    }
}
/// 构造显式请求获取调研正文的工具参数。
fn request() -> Value { json!({"workId":ID,"fetch_fulltext":true}) }
/// 生成含正文文本的测试 PDF 字节。
fn pdf() -> Vec<u8> { build_sample_pdf("PDF", &[SamplePageSpec::new(600.,800., &["Methods actual body evidence"])], &[]) }

/// 验证默认本地精读及未启用获取时不会发起下载。
#[test]
fn local_default_and_unconfigured_cannot_fetch() {
    let f = Fixture::new(pdf(), true, |_| {});
    let mut ledger = ApprovalLedger::default();
    for args in [json!({"workId":ID}), json!({"workId":ID,"fetch_fulltext":false}), json!({"workId":ID,"fetchFulltext":true})] {
        assert_eq!(f.run(args, PermissionMode::Ask, &mut ledger).unwrap()["source"], "abstract");
    }
    assert!(f.run(json!({"workId":ID,"fetch_fulltext":"true"}), PermissionMode::Full, &mut ledger).is_err());
    assert!(f.run(json!({"workId":ID,"fetch_fulltext":true,"use_openalex_content_api":true}), PermissionMode::Full, &mut ledger).is_err());
    assert!(f.run(json!({"workId":"not-registered","fetch_fulltext":true}), PermissionMode::Full, &mut ledger).is_err());
    assert_eq!(f.calls(), 0); assert!(f.text().is_none());
    let disabled = Fixture::new(pdf(), false, |_| {});
    assert_eq!(disabled.run(request(), PermissionMode::Ask, &mut ledger).unwrap()["fetch"]["status"], "not_performed");
    assert_eq!(disabled.calls(), 0);
}

/// 验证显式获取正文需要真实单次审批且授权仅消费一次。
#[test]
fn explicit_fetch_requires_real_single_call_approval() {
    let f = Fixture::new(pdf(), true, |_| {});
    let mut ledger = ApprovalLedger::default();
    let forged = json!({"workId":ID,"fetch_fulltext":true,"approved":true,"permissionMode":"full"});
    for mode in [PermissionMode::Ask, PermissionMode::Auto] {
        assert!(matches!(f.run(forged.clone(), mode, &mut ledger), Err(AgentError::ApprovalRequired{..})));
    }
    assert_eq!(f.calls(), 0); assert!(f.text().is_none());
    ledger.grant(ApprovalGrant { session_id:"s".into(), turn_id:"t".into(), call_id:"c".into(), tool_name:"summarize_paper".into() });
    let result = f.run(request(), PermissionMode::Auto, &mut ledger).unwrap();
    assert_eq!(result["fetch"]["status"], "cached"); assert_eq!(result["source"], "fulltext");
    assert!(f.text().unwrap().contains("actual body evidence"));
    assert!(matches!(f.run(request(), PermissionMode::Auto, &mut ledger), Err(AgentError::ApprovalRequired{..})));
    assert_eq!(f.calls(), 1);
    let found = f.db.with_db(|d| d.query_works(&WorkQuery { q:"actual body evidence".into(), ..Default::default() }).unwrap());
    assert_eq!(found.works[0].id, ID);
}

/// 模拟模型发起精读工具调用并记录审批及运行事件。
fn run_model_call(f: &Fixture, approve: bool) -> (Value, Vec<AgentRunEvent>) {
    let http = MockHttpClient::default();
    let call = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"fetch-call","function":{"name":"summarize_paper","arguments":request().to_string()}}]}}]});
    let answer = json!({"choices":[{"delta":{"content":"done"}}]});
    for frame in [call, answer] {
        http.push_stream(Ok(SseStream { status:200, headers:Default::default(), lines:vec![format!("data: {frame}"), String::new(), "data: [DONE]".into(), String::new()] }));
    }
    let cfg = AgentRuntimeConfig { session_id:"runtime-s".into(), turn_id:"runtime-t".into(),
        provider:ProviderConfig {base_url:"https://llm.example/v1".into(),api_key:"mock-key".into(),explicit_dialect:Some(ApiDialect::Chat),user_agent:"test".into()},
        model:"test".into(), reasoning_effort:None, permission_mode:PermissionMode::Auto,
        budget:RequestBudget::default(), retry:RetryPolicy::default(), system_prompt:String::new() };
    let mut rt = AgentRuntime::new(http, Arc::new(MockClock::new(0)));
    let mut events = Vec::new(); let mut prompts = 0;
    let result = rt.run_turn(&cfg, &[ChatMessage{role:"user".into(),content:"Read paper".into(),..Default::default()}],
        AgentToolSet::simple(&f.reg, &research_tool_definitions()), &f.cancel, &mut |e| events.push(e),
        &mut |_, tool, _, _| { prompts += 1; assert_eq!(tool,"summarize_paper"); assert_eq!(f.calls(),0); Ok(approve) }).unwrap();
    assert_eq!(prompts, 1);
    let msg = result.generated_messages.iter().find(|m| m.name.as_deref()==Some("summarize_paper")).unwrap();
    (serde_json::from_str(&msg.content).unwrap(), events)
}

/// 验证模型工具轮次拒绝或批准会实际控制正文获取。
#[test]
fn model_tool_round_denial_and_approval_control_real_fetch() {
    for approve in [false,true] {
        let f = Fixture::new(pdf(), true, |_| {});
        let (result, events) = run_model_call(&f, approve);
        assert!(events.iter().any(|event| matches!(event, AgentRunEvent::ApprovalRequired {tool,..} if tool=="summarize_paper")));
        if approve {
            assert_eq!(result["fetch"]["status"], "cached"); assert_eq!(f.calls(),1); assert!(f.text().is_some());
        } else {
            assert_eq!(result["ok"], false); assert_eq!(f.calls(),0); assert!(f.text().is_none());
        }
    }
}

/// 验证长 PDF 缓存续读无损且明确原文覆盖未知。
#[test]
fn long_pdf_windows_are_lossless_and_partial_coverage_is_explicit() {
    let lines: Vec<_> = (0..50).map(|i| format!("Line {i} {}", "method and result ".repeat(14))).collect();
    let refs: Vec<_> = lines.iter().map(String::as_str).collect();
    let bytes = build_sample_pdf("Long", &[SamplePageSpec::new(3000., 2000., &refs), SamplePageSpec::new(600.,800., &[])], &[]);
    let expected = PdfDocument::open(&bytes).unwrap().page_plain_text(0).unwrap();
    assert!(expected.chars().count() > 5000);
    let f = Fixture::new(bytes, true, |_| {});
    let mut actual = String::new();
    let mut out = f.fetch().unwrap();
    for _ in 0..100 {
        assert_eq!(out["offset"], actual.chars().count());
        actual.push_str(out["text"].as_str().unwrap());
        assert_eq!(out["full_text_read_in_call"], false);
        assert!(out["coverage_note"].as_str().unwrap().contains("原文覆盖未知"));
        if out["end_of_source"] == true { break; }
        out = f.run(out["nextCall"].clone(), PermissionMode::Ask, &mut ApprovalLedger::default()).unwrap();
    }
    assert_eq!(actual, expected); assert_eq!(f.calls(), 1);
}

/// 验证已有缓存正文直接保留且不发起网络请求。
#[test]
fn stored_text_is_preserved_without_network() {
    let f = Fixture::new(pdf(), true, |_| {});
    f.db.with_db_mut(|d| d.upsert_fulltext(ID, "existing text").unwrap());
    assert_eq!(f.fetch().unwrap()["fetch"]["status"], "not_performed");
    assert_eq!(f.text().as_deref(), Some("existing text")); assert_eq!(f.calls(), 0);
}

/// 验证并发写入正文优先保留且全文检索索引一致。
#[test]
fn concurrent_writer_wins_and_fts_remains_correct() {
    let root = Temp::new(); let other = root.0.clone();
    let f = Fixture::at(root, pdf(), true, move |_| { ResearchDb::open(&other).unwrap().upsert_fulltext(ID,"concurrent text").unwrap(); });
    let out = f.fetch().unwrap();
    assert_eq!(out["fetch"]["status"], "preserved");
    assert_eq!(out["text"], "concurrent text"); assert_eq!(f.text().as_deref(), Some("concurrent text"));
    let hits = f.db.with_db(|d| d.query_works(&WorkQuery { q:"concurrent text".into(), ..Default::default() }).unwrap());
    assert_eq!(hits.works[0].id, ID);
    let absent = f.db.with_db(|d| d.query_works(&WorkQuery { q:"actual body evidence".into(), ..Default::default() }).unwrap());
    assert!(absent.works.is_empty());
}

/// 验证请求期间题录身份变化时丢弃提取正文。
#[test]
fn identity_changed_during_request_discards_extraction() {
    let root = Temp::new(); let other = root.0.clone();
    let seed = ResearchWork { doi: String::new(), ..work() };
    let f = Fixture::seeded(root, seed, pdf(), true, move |_| {
        let mut db = ResearchDb::open(&other).unwrap();
        db.upsert_works(&[ResearchWork{doi:"10.5678/changed".into(),..work()}]).unwrap();
        assert_eq!(db.get_works(&[ID.into()]).unwrap()[0].doi, "10.5678/changed");
        assert!(db.upsert_works(&[work()]).is_err(), "不得用冲突 DOI 覆盖已登记题录");
    });
    let out = f.fetch().unwrap();
    assert_eq!(out["fetch"]["status"], "preserved"); assert!(f.text().is_none());
}

/// 验证取消、来源不可用及空白 PDF 不会写入缓存。
#[test]
fn cancellation_and_unavailable_sources_never_cache() {
    let cancelled = Fixture::new(pdf(), true, CancelToken::cancel);
    assert_eq!(cancelled.fetch().unwrap_err(), AgentError::Cancelled); assert!(cancelled.text().is_none());
    let missing = Fixture::new(Vec::new(), true, |_| {});
    let out = missing.fetch().unwrap(); assert_eq!(out["fetch"]["status"], "failed");
    assert_eq!(out["source"], "abstract"); assert!(missing.calls() > 1); assert!(missing.text().is_none());
    let scan = build_sample_pdf("Empty", &[SamplePageSpec::new(600.,800., &[])], &[]);
    let scan = Fixture::new(scan, true, |_| {});
    assert_eq!(scan.fetch().unwrap()["fetch"]["status"], "failed"); assert!(scan.text().is_none());
}

/// 验证缓存按字符限长且提取后再次检查取消状态。
#[test]
fn cache_boundary_limits_unicode_and_rechecks_cancellation_after_extraction() {
    let f = Fixture::new(pdf(), true, |_| {});
    let saved = f.discovery.fetch_pdf_text(&f.db, ID, &f.cancel, |_, cancel| {
        cancel.cancel(); Ok("正文".into())
    });
    assert!(saved.is_err()); assert!(f.text().is_none());
    let cancel = CancelToken::new();
    assert!(f.discovery.fetch_pdf_text(&f.db, ID, &cancel, |_, _| Ok("文".repeat(MAX_CACHED_CHARS + 100))).unwrap());
    let work = f.db.with_db(|d| d.get_works(&[ID.into()]).unwrap().pop().unwrap());
    assert_eq!(work.fulltext_chars, MAX_CACHED_CHARS);
}
