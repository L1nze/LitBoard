//! 会话目录切换、检查点和后台写入确认。
#![forbid(unsafe_code)]

use super::{ActiveAgentRun, AgentRunEvent, AppState, ChatMessage, DispatchEffects, SharedTranscriptSlot, SharedWaker, wake_cpui};
use super::agent_download_worker::{PreparedDownloads, check_write_allowed};
use litboard_agent::{AgentRuntimeConfig, AgentTurnOutcome, CheckpointManager, CheckpointPhase, PermissionMode, SessionDocument, SessionStore};
use litboard_net::{CancelToken, LiveHttpClient};
use std::sync::{Arc, Mutex};
use std::path::Path;
use std::sync::mpsc::{self, Sender};

/// 使用安全的自定义绝对根目录或工作区默认值。
pub fn session_store_for(config: &Path, root: &str) -> SessionStore {
    checked_session_store(config, root).unwrap_or_else(|_| SessionStore::at_workspace_root(config))
}

/// 在创建会话前校验自定义根目录及实际会话子目录。
fn checked_session_store(config: &Path, root: &str) -> Result<SessionStore, String> {
    let path = Path::new(root.trim());
    if path.components().any(|part| {
        let std::path::Component::Normal(name) = part else { return false; };
        let name = name.to_string_lossy();
        let name = if cfg!(windows) { name.trim_end_matches([' ', '.']) } else { &name };
        litboard_assets::paths::skip_moved_entry(std::ffi::OsStr::new(name), false)
    }) {
        return Err("会话目录不能位于 LitMCP 的 .ai_cache / .AI-CACHE 中".into());
    }
    let store = SessionStore::at_workspace_root(if path.is_absolute() { path } else { config });
    if path.is_absolute() {
        for dir in [path, store.sessions_root()] {
            litboard_db::validate_research_directory(dir).map_err(|e| format!("会话目录校验失败：{e}"))?;
        }
    }
    Ok(store)
}

impl AppState {
    /// 保存设置前验证会话目录草稿，避免创建缓存内的会话。
    pub(crate) fn validate_session_root(&self, root: &str) -> Result<(), String> {
        checked_session_store(&self.settings_rt.config_dir, root).map(|_| ())
    }

    /// 切换会话目录，进行中的轮次结束后再切换。
    pub(crate) fn sync_session_root(&mut self) -> bool {
        if !self.settings.allow_steering { self.view.agent.pending_steering.clear(); }
        let config = &self.settings_rt.config_dir;
        let next = match checked_session_store(config, &self.settings.agent_session_root) {
            Ok(store) => store,
            Err(err) => {
                self.view.settings.save_status = err;
                SessionStore::at_workspace_root(config)
            }
        };
        if self.agent_bridge.is_running() || self.agent_store.sessions_root() == next.sessions_root() { return false; }
        self.agent_store = next;
        self.agent_bridge.session_drafts.clear();
        self.agent_bridge.panel_document = None;
        self.pending_agent_files.clear();
        self.view.agent = Default::default();
        self.refresh_agent_panel(None);
        if self.view.agent.active_session_id.is_none() {
            self.view.agent.status_text = "无法打开会话目录，请检查路径和读写权限".into();
        }
        true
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
    pub(super) fn finalize_active_run(&mut self, (checkpoint, outcome): WorkerCompletion, toast: &mut Option<String>) {
        let Some(run) = self.agent_bridge.active_run.take() else { return };
        let can_continue = match self.persist_outcome(&run, &checkpoint, outcome, toast) {
            Ok(ready) => ready,
            Err(e) => { *toast = Some(self.session_failure(e)); return; }
        };
        let sid = run.session_id.clone();
        drop(run);
        if self.sync_session_root() { return; }
        self.refresh_agent_panel(Some(&sid));
        if can_continue && self.settings.allow_steering && !self.view.agent.pending_steering.is_empty() {
            let next_prompt = self.view.agent.pending_steering.remove(0);
            let mut fx = DispatchEffects::default();
            self.start_agent_turn(&next_prompt, &mut fx);
            if fx.toast.is_some() { *toast = fx.toast; }
        }
    }

    /// 以本轮结果替换中间检查点。
    fn persist_outcome(&self, run: &ActiveAgentRun, checkpoint: &SessionDocument, outcome: Result<AgentTurnOutcome, String>, toast: &mut Option<String>) -> Result<bool, String> {
        let mut doc = checkpoint.clone();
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
            doc.messages.push(ChatMessage { role: "error".into(), content, turn_id: Some(run.turn_id.clone()), ..Default::default() });
        }
        save_phase(&self.agent_store, checkpoint, &run.turn_id, CheckpointPhase::TurnEnd, doc)?;
        Ok(ready)
    }
}

/// 原子比较后保存检查点。
fn save_phase(store: &SessionStore, expected: &SessionDocument, turn: &str, phase: CheckpointPhase, doc: SessionDocument) -> Result<SessionDocument, String> {
    CheckpointManager::new(store.clone()).commit_checked(expected, turn, phase, doc)
        .map_err(|e| format!("检查点保存失败：{e}"))
}

pub(super) type WorkerCompletion = (SessionDocument, Result<AgentTurnOutcome, String>);
pub(super) type WorkerEvent = (AgentRunEvent, Option<Sender<()>>, Option<PreparedDownloads>);

pub(super) struct TurnEvents<'a> {
    pub cfg: &'a AgentRuntimeConfig,
    pub store: &'a SessionStore,
    pub checkpoint: SessionDocument,
    pub transcript_start: usize,
    pub transcript: SharedTranscriptSlot,
    pub tx: Sender<WorkerEvent>,
    pub waker: Option<SharedWaker>,
    pub cancel: &'a CancelToken,
    pub permission: Arc<Mutex<PermissionMode>>,
    pub research_db: Option<&'a litboard_research::SharedResearchDb>,
    pub pdf_access: &'a litboard_research::acquisition::PdfAccess,
    pub history_len: usize,
    pub failure: Option<String>,
}

impl TurnEvents<'_> {
    /// 工具前后同步提交，失败立即取消。
    pub fn emit(&mut self, ev: AgentRunEvent) {
        if self.failure.is_some() { return; }
        let phase = match &ev {
            AgentRunEvent::ToolCallStarted { .. } => Some(CheckpointPhase::BeforeTool),
            AgentRunEvent::ToolCallFinished { .. } => Some(CheckpointPhase::AfterTool),
            _ => None,
        };
        let result = phase.map_or(Ok(()), |phase| self.save_tool_checkpoint(phase)).and_then(|()| self.deliver(ev));
        if let Err(e) = result {
            self.failure = Some(e);
            self.cancel.cancel();
        }
    }

    /// 等待主线程提交领域命令。
    fn deliver(&self, ev: AgentRunEvent) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        let write = matches!(ev, AgentRunEvent::DomainCommandEmitted { .. });
        let prepared = match self.prepare_download(&ev) {
            Ok(pdfs) => pdfs,
            Err(err) => {
                if let AgentRunEvent::DomainCommandEmitted { receipt, .. } = &ev { receipt.complete(Err(err)); }
                return Ok(());
            }
        };
        self.tx.send((ev, write.then_some(tx), prepared)).map_err(|_| "主窗口已关闭")?;
        wake_cpui(&self.waker);
        if write { rx.recv().map_err(|_| "未收到写入确认")?; }
        Ok(())
    }

    /// 在已有工具线程完成网络读取，再把独占暂存文件交还主线程。
    fn prepare_download(&self, ev: &AgentRunEvent) -> Result<Option<PreparedDownloads>, String> {
        let AgentRunEvent::DomainCommandEmitted { command, approved, .. } = ev else { return Ok(None) };
        let permission = || *self.permission.lock().unwrap_or_else(|e| e.into_inner());
        check_write_allowed(self.cancel, permission(), *approved)?;
        if command.channel != "library:download-pdfs" { return Ok(None); }
        let client = LiveHttpClient::for_downloads();
        PreparedDownloads::prepare(command, self.research_db, &client, self.pdf_access, self.cancel, permission, *approved).map(Some)
    }

    /// 保存当前工具批次及已提交结果。
    fn save_tool_checkpoint(&mut self, phase: CheckpointPhase) -> Result<(), String> {
        let mut next = self.checkpoint.clone();
        let messages = self.transcript.lock().map_err(|_| "读取工具检查点失败")?;
        let suffix = messages.get(self.transcript_start..).ok_or("本轮消息检查点位置无效")?;
        next.messages.truncate(self.history_len);
        next.messages.extend_from_slice(suffix);
        drop(messages);
        self.checkpoint = save_phase(self.store, &self.checkpoint, &self.cfg.turn_id, phase, next)?;
        Ok(())
    }
}
