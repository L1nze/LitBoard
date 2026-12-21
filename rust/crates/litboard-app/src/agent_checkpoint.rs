//! 会话目录切换、检查点和后台写入确认。
#![forbid(unsafe_code)]

use super::{ActiveAgentRun, AgentRunEvent, AppState, ChatMessage, DispatchEffects, SharedTranscriptSlot, SharedWaker, wake_cpui};
use litboard_agent::{AgentRuntimeConfig, AgentTurnOutcome, CheckpointManager, CheckpointPhase, SessionDocument, SessionStore, ToolRegistry};
use litboard_net::CancelToken;
use std::path::Path;
use std::sync::mpsc::{self, Sender};

/// 使用用户指定的绝对根目录或工作区默认值。
pub fn session_store_for(config: &Path, root: &str) -> SessionStore {
    let path = Path::new(root.trim());
    SessionStore::at_workspace_root(if path.is_absolute() { path } else { config })
}

impl AppState {
    /// 切换会话目录，进行中的轮次结束后再切换。
    pub(crate) fn sync_session_root(&mut self) -> bool {
        if !self.settings.allow_steering { self.view.agent.pending_steering.clear(); }
        let next = session_store_for(&self.settings_rt.config_dir, &self.settings.agent_session_root);
        if self.agent_bridge.is_running() || self.agent_store.sessions_root() == next.sessions_root() { return false; }
        self.agent_store = next;
        self.pending_agent_files.clear();
        self.view.agent = Default::default();
        self.refresh_agent_panel(None);
        if self.view.agent.active_session_id.is_none() {
            self.view.agent.status_text = "无法打开会话目录，请检查路径和读写权限".into();
        }
        true
    }

    /// 保存本轮用户输入或未配置服务商提示。
    pub(super) fn begin_turn(&mut self, sid: &str, prompt: &str) -> Result<Option<(AgentRuntimeConfig, Vec<ChatMessage>)>, String> {
        let mut doc = self.agent_store.read(sid).map_err(|e| e.to_string())?;
        let (notes, media) = self.persist_pending_attachments(sid);
        let content = super::compose_user_body(prompt, &notes);
        doc.messages.push(ChatMessage { role: "user".into(), content, ..Default::default() });
        if !self.agent_bridge.provider.is_ready() {
            let p = &self.agent_bridge.provider;
            let content = format!("尚未配置 **{}**（`{}`）的 API Key。请打开设置填入密钥，或切换至本机 Ollama。", p.display_provider(), p.model);
            doc.messages.push(ChatMessage { role: "error".into(), content, ..Default::default() });
            self.agent_store.commit(sid, doc).map_err(|e| e.to_string())?;
            return Ok(None);
        }
        let cfg = self.build_runtime_config(sid);
        let mut history = doc.messages.clone();
        save_phase(&self.agent_store, &cfg.turn_id, CheckpointPhase::TurnStart, doc)?;
        if let Some(last) = history.last_mut() { last.media = media; }
        self.enrich_history_with_context(&mut history);
        Ok(Some((cfg, history)))
    }

    /// 保存失败后停止本轮与补充消息接续。
    pub(super) fn session_failure(&mut self, err: String) -> String {
        self.view.agent.is_streaming = false;
        self.view.agent.pending_approval = None;
        self.view.agent.pending_steering.clear();
        let msg = format!("会话保存失败，本轮已停止：{err}");
        self.view.agent.status_text = msg.clone();
        self.push_issue("error", msg.clone());
        msg
    }

    /// 仅在终态落盘成功后接续排队消息。
    pub(super) fn finalize_active_run(&mut self, outcome: Result<AgentTurnOutcome, String>, toast: &mut Option<String>) {
        let Some(run) = self.agent_bridge.active_run.take() else { return };
        let can_continue = match self.persist_outcome(&run, outcome, toast) {
            Ok(ready) => ready,
            Err(e) => { *toast = Some(self.session_failure(e)); return; }
        };
        if self.sync_session_root() { return; }
        self.refresh_agent_panel(Some(&run.session_id));
        if can_continue && self.settings.allow_steering && !self.view.agent.pending_steering.is_empty() {
            let next_prompt = self.view.agent.pending_steering.remove(0);
            let mut fx = DispatchEffects::default();
            self.start_agent_turn(&next_prompt, &mut fx);
            if fx.toast.is_some() { *toast = fx.toast; }
        }
    }

    /// 用本轮完整记录替换中间检查点，避免重复消息。
    fn persist_outcome(&self, run: &ActiveAgentRun, outcome: Result<AgentTurnOutcome, String>, toast: &mut Option<String>) -> Result<bool, String> {
        let mut doc = self.agent_store.read(&run.session_id).map_err(|e| e.to_string())?;
        if doc.turn_id != run.turn_id { return Err("会话已发生变化".into()); }
        let mut ready = false;
        let error = match outcome {
            Ok(out) => {
                ready = !out.aborted && out.error_text.is_none();
                doc.messages.truncate(run.history_len);
                doc.messages.extend(out.generated_messages);
                if out.aborted { *toast = Some("已停止生成（保留已输出内容）".into()); }
                out.error_text
            }
            Err(e) => Some(e),
        };
        if let Some(content) = error {
            *toast = Some(format!("AI 请求失败：{content}"));
            doc.messages.push(ChatMessage { role: "error".into(), content, ..Default::default() });
        }
        save_phase(&self.agent_store, &run.turn_id, CheckpointPhase::TurnEnd, doc)?;
        Ok(ready)
    }
}

/// 在真实会话存储中提交检查点。
fn save_phase(store: &SessionStore, turn: &str, phase: CheckpointPhase, doc: SessionDocument) -> Result<(), String> {
    let id = doc.id.clone();
    CheckpointManager::new(store.clone()).commit_checkpoint(&id, turn, phase, doc)
        .map(|_| ()).map_err(|e| format!("检查点保存失败：{e}"))
}

pub(super) type WorkerEvent = (AgentRunEvent, Option<Sender<()>>);

pub(super) struct TurnEvents<'a> {
    pub cfg: &'a AgentRuntimeConfig,
    pub store: &'a SessionStore,
    pub registry: &'a ToolRegistry,
    pub transcript: SharedTranscriptSlot,
    pub tx: Sender<WorkerEvent>,
    pub waker: Option<SharedWaker>,
    pub cancel: &'a CancelToken,
    pub history_len: usize,
    pub failure: Option<String>,
}

impl TurnEvents<'_> {
    /// 写入前后同步提交，出错即阻止后续指令。
    pub fn emit(&mut self, ev: AgentRunEvent) {
        if self.failure.is_some() { return; }
        if let Err(e) = self.deliver(ev) {
            self.failure = Some(e);
            self.cancel.cancel();
        }
    }

    /// 等待主线程完成领域命令后才返回工具结果。
    fn deliver(&self, ev: AgentRunEvent) -> Result<(), String> {
        match &ev {
            AgentRunEvent::ToolCallStarted { name, .. } if self.is_write(name) => self.before_tool()?,
            AgentRunEvent::ToolCallFinished { id, name, summary } if self.is_write(name) => {
                let mut doc = self.read_turn()?;
                doc.messages.push(ChatMessage {
                    role: "tool".into(), tool_call_id: Some(id.clone()), name: Some(name.clone()),
                    content: summary.clone(), ..Default::default()
                });
                save_phase(self.store, &self.cfg.turn_id, CheckpointPhase::AfterTool, doc)?;
            }
            _ => {}
        }
        let (tx, rx) = mpsc::channel();
        let write = matches!(ev, AgentRunEvent::DomainCommandEmitted { .. });
        self.tx.send((ev, write.then_some(tx))).map_err(|_| "主窗口已关闭")?;
        wake_cpui(&self.waker);
        if write { rx.recv().map_err(|_| "未收到写入确认")?; }
        Ok(())
    }

    /// 按工具注册表判断写入权限。
    fn is_write(&self, name: &str) -> bool {
        self.registry.spec_of(name).is_some_and(|spec| spec.policy.is_write)
    }

    /// 拒绝跨轮次覆盖。
    fn read_turn(&self) -> Result<SessionDocument, String> {
        let doc = self.store.read(&self.cfg.session_id).map_err(|e| e.to_string())?;
        if doc.turn_id != self.cfg.turn_id { return Err("会话已发生变化".into()); }
        Ok(doc)
    }

    /// 保存本轮工具调用，不持久化临时系统提示。
    fn before_tool(&self) -> Result<(), String> {
        let mut doc = self.read_turn()?;
        let messages = self.transcript.lock().map_err(|_| "读取工具调用失败")?;
        let start = messages.iter().rposition(|m| m.role == "user").ok_or("缺少本轮用户输入")?;
        doc.messages.truncate(self.history_len);
        doc.messages.extend_from_slice(&messages[start + 1..]);
        drop(messages);
        save_phase(self.store, &self.cfg.turn_id, CheckpointPhase::BeforeTool, doc)
    }
}
