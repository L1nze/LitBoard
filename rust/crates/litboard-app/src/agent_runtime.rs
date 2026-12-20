//! 后台非阻塞流式 Agent 桥接：独立线程运行多协议 SSE、通过 `mpsc` + `SharedWaker` 驱动 CPUI 重绘。

use crate::agent_commands::{
    AgentProviderState, compose_user_body, wait_approval_signal, wake_cpui,
};
use crate::runner::SharedWaker;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::{persist_agent_file, sync_agent_panel};
use litboard_agent::{
    AgentRunEvent, AgentRuntime, AgentRuntimeConfig, AgentToolSet, AgentTurnOutcome, ApiDialect,
    ChatMessage, ProviderConfig, RequestBudget, RetryPolicy, build_local_tool_registry,
    local_tool_definitions,
};
use litboard_net::{CancelToken, LiveHttpClient, SystemClock};
use litboard_ui::{AgentApprovalView, AgentToolCallView};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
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
    pub fn set_waker(&mut self, waker: SharedWaker) {
        self.waker = Some(waker);
    }

    /// 返回当前是否有正在运行中的后台流式任务。
    pub fn is_running(&self) -> bool {
        self.active_run.is_some()
    }

    /// 触发当前后台任务的 `CancelToken`，若存在运行中任务返回 `true`。
    pub(crate) fn cancel_active(&self) -> bool {
        if let Some(run) = &self.active_run {
            run.cancel.cancel();
            true
        } else {
            false
        }
    }

    /// 将用户审批决定写入后台审批通道。
    pub(crate) fn send_approval(&self, approved: bool) -> bool {
        self.active_run.as_ref().is_some_and(|run| run.approval_tx.send(approved).is_ok())
    }
}

impl AppState {
    /// 以编程方式设置当前 AI 服务商连接参数（供设置页、快捷配置与端到端测试调用）。
    pub fn configure_agent_provider(
        &mut self,
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        model: impl Into<String>,
        explicit_dialect: Option<ApiDialect>,
    ) {
        self.agent_bridge.provider.base_url = base_url.into();
        self.agent_bridge.provider.api_key = api_key.into();
        self.agent_bridge.provider.model = model.into();
        self.agent_bridge.provider.explicit_dialect = explicit_dialect;
        self.agent_bridge.provider.sync_to_view(&mut self.view.agent);
    }

    /// 同步会话存储与服务商运行时状态到右侧 AI 面板。
    pub(crate) fn refresh_agent_panel(&mut self, active_id: Option<&str>) {
        let mut panel = sync_agent_panel(&self.agent_store, self.permission_mode, active_id);
        panel.history_open = self.view.agent.history_open;
        panel.history_filter = self.view.agent.history_filter.clone();
        panel.prompt_tokens = self.view.agent.prompt_tokens;
        panel.completion_tokens = self.view.agent.completion_tokens;
        panel.total_tokens = self.view.agent.total_tokens;
        self.agent_bridge.provider.sync_to_view(&mut panel);
        self.view.agent = panel;
    }

    /// 持久化用户消息与多模态附件，并启动真实非阻塞后台流式对话（未配密钥时给出清晰引导）。
    pub(crate) fn start_agent_turn(&mut self, prompt: &str, fx: &mut DispatchEffects) {
        if self.agent_bridge.active_run.is_some() {
            fx.toast = Some("AI 正在生成中，请先停止或等待完成".into());
            return;
        }
        let Some(sid) = self.view.agent.active_session_id.clone() else { return };
        let saved_notes = self.persist_pending_attachments(&sid);
        let Ok(mut doc) = self.agent_store.read(&sid) else { return };
        doc.messages.push(ChatMessage { role: "user".into(), content: compose_user_body(prompt, &saved_notes), ..Default::default() });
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
        let history = doc.messages.clone();
        let _ = self.agent_store.commit(&sid, doc);
        self.refresh_agent_panel(Some(&sid));
        self.spawn_agent_worker(&sid, history);
    }

    /// 在独立后台线程启动真实 `LiveHttpClient` + `AgentRuntime`，主线程 0 阻塞。
    fn spawn_agent_worker(&mut self, sid: &str, history: Vec<ChatMessage>) {
        let cancel = CancelToken::new();
        let (ev_tx, ev_rx) = mpsc::channel();
        let (app_tx, app_rx) = mpsc::channel::<bool>();
        let (out_tx, out_rx) = mpsc::channel();
        let cfg = self.build_runtime_config(sid);
        let ws = Arc::new(self.workspace_ref().clone());
        let ft = self.fulltext.clone();
        let waker = self.agent_bridge.waker.clone();
        let cancel_bg = cancel.clone();
        thread::spawn(move || {
            let reg = build_local_tool_registry(ws, ft);
            let defs = local_tool_definitions();
            let mut rt = AgentRuntime::new(LiveHttpClient::for_llm(), Arc::new(SystemClock));
            let res = rt.run_turn(
                &cfg, &history, AgentToolSet { registry: &reg, definitions: &defs }, &cancel_bg,
                &mut |ev| { let _ = ev_tx.send(ev); wake_cpui(&waker); },
                &mut |_, _, _, tok| wait_approval_signal(&app_rx, tok),
            );
            let _ = out_tx.send(res.map_err(|e| e.to_string()));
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

    /// 非阻塞轮询后台流式事件通道，逐帧更新流式文本、工具卡片、审批条与完成落盘。
    pub fn poll_agent_events(&mut self) -> Option<String> {
        let mut drained = Vec::new();
        if let Some(run) = &self.agent_bridge.active_run {
            while let Ok(ev) = run.events_rx.try_recv() {
                drained.push(ev);
            }
        }
        let mut toast = None;
        let mut terminal = false;
        for ev in drained {
            if let Some(t) = self.apply_single_run_event(ev, &mut terminal) {
                toast = Some(t);
            }
        }
        if let Some(out) = self.agent_bridge.active_run.as_ref().and_then(|r| r.outcome_rx.try_recv().ok()) {
            self.finalize_active_run(out, &mut toast);
        } else if terminal {
            self.view.agent.is_streaming = false;
        }
        toast
    }

    /// 将单条 `AgentRunEvent` 投影到 UI 视图，并在收到放行的领域命令时立即落库。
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
            AgentRunEvent::Finished | AgentRunEvent::Cancelled => *terminal = true,
            AgentRunEvent::Failed(err) => { *terminal = true; self.view.agent.status_text = format!("失败：{err}"); }
        }
        None
    }

    /// 标记指定工具卡片完成并清除其对应的待审批条。
    fn mark_tool_finished(&mut self, id: &str, summary: String) {
        if let Some(t) = self.view.agent.streaming_tools.iter_mut().find(|t| t.id == id) {
            t.summary = summary;
            t.finished = true;
        }
        if self.view.agent.pending_approval.as_ref().is_some_and(|a| a.id == id) {
            self.view.agent.pending_approval = None;
        }
    }

    /// 回收已结束的后台线程并将最终消息序列持久化至 `SessionStore`。
    fn finalize_active_run(&mut self, outcome: Result<AgentTurnOutcome, String>, toast: &mut Option<String>) {
        let Some(run) = self.agent_bridge.active_run.take() else { return };
        let sid = run.session_id;
        if let Ok(mut doc) = self.agent_store.read(&sid) {
            match outcome {
                Ok(out) => {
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
    }

    /// 落盘待发送多模态附件并返回可读摘要行。
    fn persist_pending_attachments(&mut self, sid: &str) -> Vec<String> {
        std::mem::take(&mut self.pending_agent_files)
            .into_iter()
            .filter_map(|p| persist_agent_file(&self.agent_store, sid, &p))
            .collect()
    }

    /// 组装本轮多步 `AgentRuntimeConfig`（携带当前选中文献上下文提示）。
    fn build_runtime_config(&mut self, sid: &str) -> AgentRuntimeConfig {
        let focus = self.view.selected_paper().map(|p| format!("当前选中文献：{} (ID: {})", p.title, p.id.as_str())).unwrap_or_default();
        AgentRuntimeConfig {
            session_id: sid.to_owned(),
            turn_id: format!("turn_{}", self.next_seq()),
            provider: ProviderConfig {
                base_url: self.agent_bridge.provider.base_url.clone(),
                api_key: self.agent_bridge.provider.api_key.clone(),
                explicit_dialect: self.agent_bridge.provider.explicit_dialect,
                user_agent: "LitBoard-Rust/0.2".into(),
            },
            model: self.agent_bridge.provider.model.clone(),
            reasoning_effort: self.agent_bridge.provider.reasoning_effort.api_value(),
            permission_mode: self.permission_mode,
            budget: RequestBudget::default(),
            retry: RetryPolicy::default(),
            system_prompt: format!("你是 LitBoard 学术文献助手。优先调用本地工具检索库内文献与全文，回复支持 Markdown、表格与 LaTeX 公式。{focus}"),
        }
    }
}
