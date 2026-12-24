//! 隔离会话、合成多 PDF 和三协议离线模型。

use litboard_agent::{AgentRunEvent, AgentRuntime, AgentRuntimeConfig, AgentToolSet, AgentTurnOutcome, ApiDialect, ChatMessage, PermissionMode, ProviderConfig, ResearchToolDeps, SessionStore, ToolRegistry, WebSearchConfig, register_research_tools, register_session_file_tools, research_tool_definitions};
use litboard_net::{CancelToken, MockHttpClient, SseStream, SystemClock};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_protocol::WorkspaceSnapshot;
use litboard_research::{LiveDiscoveryClient, SharedResearchDb};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex}};

pub(super) struct Fixture {
    pub root: PathBuf,
    pub store: SessionStore,
    pub sid: String,
    pub file: String,
    pub workspace: Arc<WorkspaceSnapshot>,
}

impl Fixture {
    /// 创建合成文献、PDF 和隔离会话。
    pub fn open() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../.tmp/solFix20261224/evidence/aivision")
            .join(litboard_agent::session_types::generate_session_id());
        let store = SessionStore::at_workspace_root(&root);
        let (entry, _) = store.create("vision tools", "gpt-4o").unwrap();
        let pdf = sample_pdf([(612.0, 792.0), (10_000.0, 18_000.0)], "Session PDF");
        let attachment = store.save_attachment(&entry.id, "reference.pdf", &pdf, "application/pdf", "reference").unwrap();
        store.save_attachment(&entry.id, "reference.pdf", &pdf, "application/pdf", "duplicate name").unwrap();
        let workspace = Arc::new(paper_with_two_pdfs(&root));
        Self { root, store, sid: entry.id, file: attachment.id, workspace }
    }

    /// 注册隔离会话的真实参考和调研工具。
    pub fn registry(&self, http: &MockHttpClient, cancel: &CancelToken) -> ToolRegistry {
        let http: Arc<dyn litboard_net::HttpClient> = Arc::new(http.clone());
        let mut registry = ToolRegistry::default();
        register_research_tools(&mut registry, ResearchToolDeps {
            workspace: self.workspace.clone(), fulltext: None,
            research_db: Arc::new(SharedResearchDb::open_in_memory().unwrap()),
            discovery: LiveDiscoveryClient::new(http.clone()), http,
            graph_slot: Arc::new(Mutex::new(None)), session_store: Some(self.store.clone()),
            web_search: WebSearchConfig { enabled: false, api_key: String::new(), base_url: String::new() },
            cancel: cancel.clone(),
        });
        register_session_file_tools(&mut registry, self.store.clone());
        registry
    }
}

impl Drop for Fixture {
    /// 清理本测试的新建会话。
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); }
}

/// 创建可区分的两页文档。
fn sample_pdf(dimensions: [(f64, f64); 2], title: &str) -> Vec<u8> {
    let [first, second] = dimensions;
    let pages = [SamplePageSpec::new(first.0, first.1, &["First page"]), SamplePageSpec::new(second.0, second.1, &["Second page"])];
    build_sample_pdf(title, &pages, &[])
}

/// 构造具有不同图像尺寸的两个正式库附件。
fn paper_with_two_pdfs(root: &Path) -> WorkspaceSnapshot {
    let primary = root.join("main.pdf");
    let supplement = root.join("supplement.pdf");
    std::fs::write(&primary, sample_pdf([(310.0, 360.0), (330.0, 400.0)], "Main PDF")).unwrap();
    std::fs::write(&supplement, sample_pdf([(500.0, 600.0), (700.0, 400.0)], "Supplement PDF")).unwrap();
    serde_json::from_value(json!({"papers":[{"id":"pub-1","pdfPath":primary,"attachments":[
        {"id":"main-pdf","kind":"pdf","path":primary},
        {"id":"supp-pdf","kind":"pdf","path":supplement}
    ]}]})).unwrap()
}

/// 返回三个协议下的假模型工具调用。
pub(super) fn push_calls(http: &MockHttpClient, dialect: ApiDialect, calls: &[(&str, Value)]) {
    let mut frames = Vec::new();
    for (i, (name, args)) in calls.iter().enumerate() {
        let id = format!("call_{i}");
        let arguments = args.to_string();
        match dialect {
            ApiDialect::Chat => frames.push(json!({"choices":[{"delta":{"tool_calls":[
                {"index":i,"id":id,"type":"function","function":{"name":name,"arguments":arguments}}
            ]}}]})),
            ApiDialect::Responses => frames.push(json!({"type":"response.output_item.added",
                "item":{"id":id,"call_id":id,"type":"function_call","name":name,"arguments":arguments}})),
            ApiDialect::Messages => {
                frames.push(json!({"type":"content_block_start","index":i,
                    "content_block":{"type":"tool_use","id":id,"name":name,"input":{}}}));
                frames.push(json!({"type":"content_block_delta","index":i,"delta":{"type":"input_json_delta","partial_json":arguments}}));
            }
        }
    }
    push_frames(http, dialect, frames);
}

/// 模拟完成回复或工具后的一轮文字回复。
pub(super) fn push_done(http: &MockHttpClient, dialect: ApiDialect) {
    let body = match dialect {
        ApiDialect::Chat => json!({"choices":[{"delta":{"content":"ok"}}]}),
        ApiDialect::Responses => json!({"type":"response.output_text.delta","delta":"ok"}),
        ApiDialect::Messages => json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"ok"}}),
    };
    push_frames(http, dialect, vec![body]);
}

/// 以内存流返回完整模拟事件。
fn push_frames(http: &MockHttpClient, dialect: ApiDialect, frames: Vec<Value>) {
    let ending = match dialect {
        ApiDialect::Chat => "data: [DONE]".into(),
        ApiDialect::Responses => r#"data: {"type":"response.completed"}"#.into(),
        ApiDialect::Messages => r#"data: {"type":"message_stop"}"#.into(),
    };
    let mut lines = frames.into_iter().map(|frame| format!("data: {frame}")).collect::<Vec<_>>();
    lines.push(ending);
    http.push_stream(Ok(SseStream {status:200, headers:Default::default(), lines}));
}

/// 构造单轮视觉或文字模拟模型配置。
pub(super) fn config(fixture: &Fixture, dialect: ApiDialect) -> AgentRuntimeConfig {
    let model = if dialect == ApiDialect::Messages { "claude-sonnet-4" } else { "gpt-4o" };
    AgentRuntimeConfig {
        session_id: fixture.sid.clone(), turn_id: "vision-turn".into(), model: model.into(),
        provider: ProviderConfig { base_url: "http://127.0.0.1".into(), explicit_dialect: Some(dialect),
            api_key:String::new(), user_agent:String::new() },
        reasoning_effort: None, permission_mode: PermissionMode::Full, budget: Default::default(),
        retry: Default::default(), system_prompt: String::new(),
    }
}

/// 在内存中运行真实工具闭环并检查共享历史。
pub(super) fn run(fixture: &Fixture, http: &MockHttpClient, cfg: &AgentRuntimeConfig, cancel: &CancelToken,
    mut event: impl FnMut(&AgentRunEvent), approve: bool) -> AgentTurnOutcome {
    let registry = fixture.registry(http, cancel);
    let definitions = research_tool_definitions();
    let transcript = Arc::new(Mutex::new(Vec::new()));
    let mut tools = AgentToolSet::simple(&registry, &definitions);
    tools.transcript_slot = Some(Arc::clone(&transcript));
    let history = [ChatMessage { role: "user".into(), content: "Read both pages".into(), ..Default::default() }];
    let mut on_event = |item| {
        assert!(transcript.lock().unwrap().iter().all(|msg| msg.media.is_empty()));
        event(&item);
    };
    let outcome = AgentRuntime::new(http.clone(), Arc::new(SystemClock)).run_turn(cfg, &history,
        tools, cancel, &mut on_event, &mut |_, _, _, _| Ok(approve)).unwrap();
    let mut persisted = fixture.store.read(&fixture.sid).unwrap();
    persisted.messages.extend(outcome.generated_messages.clone());
    fixture.store.commit(&fixture.sid, persisted).unwrap();
    outcome
}

/// 解析离线模型实际收到的请求体。
pub(super) fn requests(http: &MockHttpClient) -> Vec<Value> {
    http.recorded_requests().iter().map(|r| serde_json::from_slice(r.body.as_deref().unwrap()).unwrap()).collect()
}
