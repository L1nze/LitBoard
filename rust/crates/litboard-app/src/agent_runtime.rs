//! 后台非阻塞流式 Agent 桥接：独立线程运行多协议 SSE、完整调研工具链与 `SharedWaker` 驱动重绘。

use crate::agent_commands::{
    AgentProviderState, compose_user_body, wait_approval_signal, wake_cpui,
};
use crate::research_bridge::{
    encode_image_media, project_citation_graph, project_graph_summary, project_plan_to_view,
};
use crate::runner::SharedWaker;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::{persist_agent_file, sync_agent_panel};
use litboard_agent::{
    AgentRunEvent, AgentRuntime, AgentRuntimeConfig, AgentToolSet, AgentTurnOutcome, ApiDialect,
    ChatMessage, MessageMedia, ProviderConfig, RequestBudget, ResearchToolDeps, RetryPolicy,
    SharedGraphSlot, SharedPlanState, SharedTranscriptSlot, build_local_tool_registry,
    local_tool_definitions, register_download_tools, register_plan_tools, register_research_tools,
    register_session_file_tools, research_tool_definitions,
};
use litboard_net::{CancelToken, LiveHttpClient, SystemClock};
use litboard_research::LiveDiscoveryClient;
use litboard_ui::{AgentApprovalView, AgentToolCallView};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

/// 后台运行中的单轮流式 Agent 句柄。
struct ActiveAgentRun {
    session_id: String,
    cancel: CancelToken,
    events_rx: Receiver<AgentRunEvent>,
    approval_tx: Sender<bool>,
    outcome_rx: Receiver<Result<AgentTurnOutcome, String>>,
}

/// 组合根持有的服务商状态与非阻塞后台流式运行时桥接器。
#[derive(Default)]
pub struct AgentBridge {
    /// 服务商端点、模型、密钥与推理强度状态。
    pub(crate) provider: AgentProviderState,
    active_run: Option<ActiveAgentRun>,
    waker: Option<SharedWaker>,
}

impl AgentBridge {
    /// 绑定 CPUI 共享唤醒器，确保每次收到流式 delta 即时唤醒主线程重绘。
    pub fn set_waker(&mut self, waker: SharedWaker) { self.waker = Some(waker); }

    /// 返回当前是否有正在运行中的后台流式任务。
    pub fn is_running(&self) -> bool { self.active_run.is_some() }

    /// 触发当前后台任务的 `CancelToken`，若存在运行中任务返回 `true`。
    pub(crate) fn cancel_active(&self) -> bool {
        self.active_run.as_ref().is_some_and(|r| { r.cancel.cancel(); true })
    }

    /// 将用户审批决定写入后台审批通道。
    pub(crate) fn send_approval(&self, approved: bool) -> bool {
        self.active_run.as_ref().is_some_and(|run| run.approval_tx.send(approved).is_ok())
    }
}

impl AppState {
    /// 以编程方式设置当前 AI 服务商连接参数（供设置页、快捷配置与端到端测试调用）。
    pub fn configure_agent_provider(&mut self, base_url: impl Into<String>, api_key: impl Into<String>, model: impl Into<String>, explicit_dialect: Option<ApiDialect>) {
        self.agent_bridge.provider.base_url = base_url.into();
        self.agent_bridge.provider.api_key = api_key.into();
        self.agent_bridge.provider.model = model.into();
        self.agent_bridge.provider.explicit_dialect = explicit_dialect;
        self.agent_bridge.provider.sync_to_view(&mut self.view.agent);
    }

    /// 同步会话存储与服务商运行时状态到右侧 AI 面板（保留计划条、图摘要、排队与 Token 统计）。
    pub(crate) fn refresh_agent_panel(&mut self, active_id: Option<&str>) {
        let mut panel = sync_agent_panel(&self.agent_store, self.permission_mode, active_id);
        let prev = &self.view.agent;
        panel.history_open = prev.history_open;
        panel.history_filter = prev.history_filter.clone();
        (panel.prompt_tokens, panel.completion_tokens, panel.total_tokens) = (prev.prompt_tokens, prev.completion_tokens, prev.total_tokens);
        (panel.plan, panel.plan_expanded) = (prev.plan.clone(), prev.plan_expanded);
        (panel.latest_graph_summary, panel.pending_steering) = (prev.latest_graph_summary.clone(), prev.pending_steering.clone());
        (panel.muted_context_chips, panel.notes_extra) = (prev.muted_context_chips.clone(), prev.notes_extra.clone());
        self.agent_bridge.provider.sync_to_view(&mut panel);
        self.view.agent = panel;
        self.sync_advanced_notes();
    }

    /// 持久化用户消息与多模态附件，并启动真实非阻塞后台流式对话（生成中自动入排队，未配密钥给指引）。
    pub(crate) fn start_agent_turn(&mut self, prompt: &str, fx: &mut DispatchEffects) {
        if self.agent_bridge.active_run.is_some() {
            let trimmed = prompt.trim().to_owned();
            if !trimmed.is_empty() && self.view.agent.pending_steering.len() < 8 {
                self.view.agent.pending_steering.push(trimmed);
                fx.toast = Some("已加入排队（当前生成结束后自动接续）".into());
            }
            return;
        }
        let Some(sid) = self.view.agent.active_session_id.clone() else { return };
        let (saved_notes, media) = self.persist_pending_attachments(&sid);
        let Ok(mut doc) = self.agent_store.read(&sid) else { return };
        let user_text = compose_user_body(prompt, &saved_notes);
        doc.messages.push(ChatMessage { role: "user".into(), content: user_text.clone(), ..Default::default() });
        if !self.agent_bridge.provider.is_ready() {
            let msg = format!(
                "尚未配置 **{}**（`{}`）的 API Key。请点击上方「打开设置」或左下角服务商菜单填入密钥，或切换至本机 Ollama 后再发送。",
                self.agent_bridge.provider.display_provider(), self.agent_bridge.provider.model
            );
            doc.messages.push(ChatMessage { role: "error".into(), content: msg, ..Default::default() });
            let _ = self.agent_store.commit(&sid, doc);
            self.refresh_agent_panel(Some(&sid));
            fx.toast = Some("未配置 API Key，请先配置服务商".into());
            return;
        }
        let mut history = doc.messages.clone();
        if !media.is_empty() && let Some(last) = history.last_mut() { last.media = media; }
        self.enrich_history_with_context(&mut history);
        let _ = self.agent_store.commit(&sid, doc);
        self.refresh_agent_panel(Some(&sid));
        self.spawn_agent_worker(&sid, history);
    }

    /// 在独立后台线程启动真实 `LiveHttpClient` + `AgentRuntime` 与全套调研工具，主线程 0 阻塞。
    fn spawn_agent_worker(&mut self, sid: &str, history: Vec<ChatMessage>) {
        let cancel = CancelToken::new();
        let (ev_tx, ev_rx) = mpsc::channel();
        let (app_tx, app_rx) = mpsc::channel::<bool>();
        let (out_tx, out_rx) = mpsc::channel();
        let cfg = self.build_runtime_config(sid);
        let ws = Arc::new(self.workspace_ref().clone());
        self.ensure_fulltext_loaded();
        let (ft, rdb, store) = (self.fulltext.clone(), self.research_db.clone(), self.agent_store.clone());
        let (waker, cancel_bg) = (self.agent_bridge.waker.clone(), cancel.clone());
        thread::spawn(move || {
            let res = run_worker_turn(cfg, history, ws, ft, rdb, store, cancel_bg, ev_tx, app_rx, waker.clone());
            let _ = out_tx.send(res);
            wake_cpui(&waker);
        });
        self.agent_bridge.active_run = Some(ActiveAgentRun {
            session_id: sid.to_owned(), cancel, events_rx: ev_rx, approval_tx: app_tx, outcome_rx: out_rx,
        });
        self.reset_streaming_view();
    }

    /// 重置 UI 流式展示区并进入生成态。
    fn reset_streaming_view(&mut self) {
        self.view.agent.is_streaming = true;
        self.view.agent.streaming_text.clear();
        self.view.agent.streaming_reasoning.clear();
        self.view.agent.streaming_tools.clear();
        self.view.agent.pending_approval = None;
        self.view.agent.status_text = "连接模型中…".into();
    }

    /// 非阻塞轮询后台流式事件通道，逐帧更新流式文本、工具卡片、计划进度条、引文图与完成落盘。
    pub fn poll_agent_events(&mut self) -> Option<String> {
        let mut drained = Vec::new();
        if let Some(run) = &self.agent_bridge.active_run {
            while let Ok(ev) = run.events_rx.try_recv() { drained.push(ev); }
        }
        let (mut toast, mut terminal) = (None, false);
        for ev in drained {
            if let Some(t) = self.apply_single_run_event(ev, &mut terminal) { toast = Some(t); }
        }
        if let Some(out) = self.agent_bridge.active_run.as_ref().and_then(|r| r.outcome_rx.try_recv().ok()) {
            self.finalize_active_run(out, &mut toast);
        } else if terminal {
            self.view.agent.is_streaming = false;
        }
        toast
    }

    /// 将单条 `AgentRunEvent` 投影到 UI 视图，并在收到放行领域命令或引文图时立即同步。
    fn apply_single_run_event(&mut self, ev: AgentRunEvent, terminal: &mut bool) -> Option<String> {
        match ev {
            AgentRunEvent::TextDelta(t) => { self.view.agent.streaming_text.push_str(&t); self.view.agent.status_text = "流式生成中…".into(); }
            AgentRunEvent::ReasoningDelta(r) => { self.view.agent.streaming_reasoning.push_str(&r); self.view.agent.status_text = "推理思考中…".into(); }
            AgentRunEvent::ToolCallStarted { id, name, args } => {
                self.view.agent.status_text = format!("调用工具：{name}");
                self.view.agent.streaming_tools.push(AgentToolCallView { id, name, args, summary: String::new(), finished: false });
            }
            AgentRunEvent::ToolCallFinished { id, summary, .. } => self.mark_tool_finished(&id, summary),
            AgentRunEvent::ApprovalRequired { id, tool, summary } => {
                self.view.agent.status_text = format!("等待审批：{tool}");
                self.view.agent.pending_approval = Some(AgentApprovalView { id, tool, summary });
            }
            AgentRunEvent::DomainCommandEmitted { command, .. } => return self.apply_agent_domain_command(command),
            AgentRunEvent::UsageUpdate { prompt_tokens, completion_tokens, total_tokens } => {
                self.view.agent.prompt_tokens = prompt_tokens;
                self.view.agent.completion_tokens = completion_tokens;
                self.view.agent.total_tokens = total_tokens;
            }
            AgentRunEvent::PlanUpdated(plan) => self.view.agent.plan = Some(project_plan_to_view(&plan)),
            AgentRunEvent::CitationGraphBuilt(graph) => {
                self.view.agent.latest_graph_summary = Some(project_graph_summary(&graph));
                if let Some(db) = &self.research_db {
                    self.view.graph_view = project_citation_graph(&graph, db, "AI 调研引文网络");
                }
            }
            AgentRunEvent::Finished | AgentRunEvent::Cancelled => *terminal = true,
            AgentRunEvent::Failed(err) => { *terminal = true; self.view.agent.status_text = format!("失败：{err}"); }
        }
        None
    }

    /// 标记指定工具卡片完成并清除其对应的待审批条。
    fn mark_tool_finished(&mut self, id: &str, summary: String) {
        if let Some(t) = self.view.agent.streaming_tools.iter_mut().find(|t| t.id == id) { (t.summary, t.finished) = (summary, true); }
        if self.view.agent.pending_approval.as_ref().is_some_and(|a| a.id == id) { self.view.agent.pending_approval = None; }
    }

    /// 回收已结束的后台线程并将最终消息序列持久化至 `SessionStore`；正常结束时自动接续排队要求。
    fn finalize_active_run(&mut self, outcome: Result<AgentTurnOutcome, String>, toast: &mut Option<String>) {
        let Some(run) = self.agent_bridge.active_run.take() else { return };
        let sid = run.session_id;
        let mut can_drain_steering = false;
        if let Ok(mut doc) = self.agent_store.read(&sid) {
            match outcome {
                Ok(out) => {
                    can_drain_steering = !out.aborted && out.error_text.is_none();
                    doc.messages.extend(out.generated_messages);
                    if let Some(err) = out.error_text {
                        doc.messages.push(ChatMessage { role: "error".into(), content: err, ..Default::default() });
                    }
                    let _ = self.agent_store.commit(&sid, doc);
                    if out.aborted { *toast = Some("已停止生成（保留已输出内容）".into()); }
                }
                Err(err) => {
                    doc.messages.push(ChatMessage { role: "error".into(), content: format!("请求失败：{err}"), ..Default::default() });
                    let _ = self.agent_store.commit(&sid, doc);
                    *toast = Some(format!("AI 请求失败：{err}"));
                }
            }
        }
        self.refresh_agent_panel(Some(&sid));
        if can_drain_steering && !self.view.agent.pending_steering.is_empty() {
            let next_prompt = self.view.agent.pending_steering.remove(0);
            let mut fx = DispatchEffects::default();
            self.start_agent_turn(&next_prompt, &mut fx);
            if toast.is_none() { *toast = fx.toast; }
        }
    }

    /// 落盘待发送多模态附件并编码图片为 Base64 `MessageMedia`。
    fn persist_pending_attachments(&mut self, sid: &str) -> (Vec<String>, Vec<MessageMedia>) {
        let (mut notes, mut media) = (Vec::new(), Vec::new());
        for p in std::mem::take(&mut self.pending_agent_files) {
            if let Some(m) = encode_image_media(&p) { media.push(m); }
            if let Some(s) = persist_agent_file(&self.agent_store, sid, &p) { notes.push(s); }
        }
        (notes, media)
    }

    /// 组装本轮多步 `AgentRuntimeConfig`（携带当前未静音的实时阅读上下文前言）。
    fn build_runtime_config(&mut self, sid: &str) -> AgentRuntimeConfig {
        let focus = self.build_agent_context_preamble();
        AgentRuntimeConfig {
            session_id: sid.to_owned(), turn_id: format!("turn_{}", self.next_seq()),
            provider: ProviderConfig {
                base_url: self.agent_bridge.provider.base_url.clone(),
                api_key: self.agent_bridge.provider.api_key.clone(),
                explicit_dialect: self.agent_bridge.provider.explicit_dialect,
                user_agent: "LitBoard-Rust/0.2".into(),
            },
            model: self.agent_bridge.provider.model.clone(),
            reasoning_effort: self.agent_bridge.provider.reasoning_effort.api_value(),
            permission_mode: self.permission_mode,
            budget: RequestBudget::default(), retry: RetryPolicy::default(),
            system_prompt: format!("你是 LitBoard 学术调研助手。善用调研计划（附 [cN] 证据）、多源文献发现、本地/调研库检索、引文图与笔记工具，回复支持 Markdown、表格与 LaTeX 公式。{focus}"),
        }
    }
}

/// 后台工作线程入口：装配主库 + 调研库 + 计划 + 会话文件 + OA 下载全套工具并驱动 `AgentRuntime`。
#[allow(clippy::too_many_arguments)]
fn run_worker_turn(cfg: AgentRuntimeConfig, history: Vec<ChatMessage>, ws: Arc<litboard_model::WorkspaceSnapshot>, ft: Option<Arc<litboard_search::SharedFulltextStore>>, rdb: Option<Arc<litboard_research::SharedResearchDb>>, store: litboard_agent::SessionStore, cancel: CancelToken, ev_tx: Sender<AgentRunEvent>, app_rx: Receiver<bool>, waker: Option<SharedWaker>) -> Result<AgentTurnOutcome, String> {
    let mut reg = build_local_tool_registry(Arc::clone(&ws), ft.clone());
    let mut defs = local_tool_definitions();
    let plan_slot: SharedPlanState = Arc::new(Mutex::new(None));
    let transcript_slot: SharedTranscriptSlot = Arc::new(Mutex::new(history.clone()));
    let graph_slot: SharedGraphSlot = Arc::new(Mutex::new(None));
    if let Some(db) = rdb {
        let http: Arc<dyn litboard_net::HttpClient> = Arc::new(LiveHttpClient::for_llm());
        register_research_tools(&mut reg, ResearchToolDeps {
            workspace: ws, fulltext: ft, research_db: db, http: Arc::clone(&http),
            discovery: LiveDiscoveryClient::new(http), graph_slot: Arc::clone(&graph_slot),
            session_store: Some(store.clone()), web_search: litboard_agent::WebSearchConfig::from_env(),
            cancel: cancel.clone(),
        });
        defs.extend(research_tool_definitions());
    }
    register_plan_tools(&mut reg, Arc::clone(&plan_slot), Arc::clone(&transcript_slot));
    register_session_file_tools(&mut reg, store);
    register_download_tools(&mut reg);
    let mut rt = AgentRuntime::new(LiveHttpClient::for_llm(), Arc::new(SystemClock));
    let tool_set = AgentToolSet { registry: &reg, definitions: &defs, plan_slot: Some(plan_slot), transcript_slot: Some(transcript_slot), graph_slot: Some(graph_slot) };
    rt.run_turn(&cfg, &history, tool_set, &cancel, &mut |ev| { let _ = ev_tx.send(ev); wake_cpui(&waker); }, &mut |_, _, _, tok| wait_approval_signal(&app_rx, tok)).map_err(|e| e.to_string())
}
