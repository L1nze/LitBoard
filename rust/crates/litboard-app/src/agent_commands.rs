//! AI 写入工具领域命令执行（`CommandEnvelope` -> 工作区持久化）与服务商预设/环境辅助。

use crate::actions_library::now_millis;
use crate::runner::SharedWaker;
use crate::state::{AppState, DispatchEffects};
use litboard_agent::{ApiDialect, provider_label};
use litboard_model::normalize_paper;
use litboard_net::{CancelToken, UrlPolicy, validate_url};
use litboard_protocol::CommandEnvelope;
use litboard_types::PaperId;
use litboard_ui::{AgentProviderPresetView, AgentReasoningEffort};
use serde_json::Value;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

/// 组合根持有的服务商配置、推理档位与默认连接参数。
pub struct AgentProviderState {
    /// 内置服务商与模型预设清单。
    pub(crate) presets: Vec<AgentProviderPresetView>,
    /// 当前选中预设下标。
    pub(crate) active_preset: usize,
    /// 当前端点 Base URL。
    pub(crate) base_url: String,
    /// 当前模型标识。
    pub(crate) model: String,
    /// 当前 API Key（本地模型可为空）。
    pub(crate) api_key: String,
    /// 可选显式指定的接口协议。
    pub(crate) explicit_dialect: Option<ApiDialect>,
    /// 当前推理强度档位。
    pub(crate) reasoning_effort: AgentReasoningEffort,
}

impl Default for AgentProviderState {
    fn default() -> Self {
        let presets = default_provider_presets();
        let (base_url, model, api_key) = load_initial_provider_from_env(&presets[0]);
        Self {
            presets,
            active_preset: 0,
            base_url,
            model,
            api_key,
            explicit_dialect: None,
            reasoning_effort: AgentReasoningEffort::Default,
        }
    }
}

impl AgentProviderState {
    /// 判断当前服务商是否已具备可用凭据（本机 localhost/Ollama 无需密钥）。
    pub fn is_ready(&self) -> bool {
        if !self.api_key.trim().is_empty() {
            return true;
        }
        validate_url(&self.base_url, UrlPolicy::HttpsOrLocalhost)
            .map(|u| litboard_net::url::is_localhost_name(&u.host))
            .unwrap_or(false)
    }

    /// 返回当前展示用服务商名称。
    pub fn display_provider(&self) -> String {
        let lbl = provider_label(&self.base_url);
        if !lbl.is_empty() {
            lbl
        } else {
            self.presets.get(self.active_preset).map(|p| p.provider_name.clone()).unwrap_or_else(|| "Custom".into())
        }
    }

    /// 将当前服务商、模型、预设与密钥就绪状态同步到 UI 视图。
    pub fn sync_to_view(&self, view: &mut litboard_ui::AgentPanelState) {
        view.provider_presets = self.presets.clone();
        view.active_preset_index = self.active_preset;
        view.provider_label = self.display_provider();
        view.model_name = self.model.clone();
        view.quick_base_url = self.base_url.clone();
        view.quick_model = self.model.clone();
        view.api_key_configured = self.is_ready();
        view.reasoning_effort = self.reasoning_effort;
    }
}

impl AppState {
    /// 执行一条由 Agent 运行时放行并签发的写入工具领域命令，返回执行提示文案。
    pub(crate) fn apply_agent_domain_command(&mut self, envelope: CommandEnvelope) -> Option<String> {
        let channel = envelope.channel.clone();
        let payload: Value = serde_json::from_str(envelope.payload.as_str()).ok()?;
        let args = payload.get("args")?;
        self.command_log.push(envelope);
        match channel.as_str() {
            "library:update-paper-tags" => self.exec_update_paper_tags(args),
            "library:append-paper-note" => self.exec_append_paper_note(args),
            "library:set-paper-status" => self.exec_set_paper_status(args),
            _ => None,
        }
    }

    /// 执行 `update_paper_tags` 领域命令并持久化更新。
    fn exec_update_paper_tags(&mut self, args: &Value) -> Option<String> {
        let pid = extract_paper_id(args)?;
        let mut paper = self.workspace_ref().papers.iter().find(|p| p.id.as_str() == pid)?.clone();
        if let Some(set_arr) = args.get("setTags").and_then(Value::as_array) {
            paper.tags = set_arr.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        }
        if let Some(add_arr) = args.get("addTags").and_then(Value::as_array) {
            for tag in add_arr.iter().filter_map(Value::as_str) {
                if !paper.tags.iter().any(|t| t == tag) {
                    paper.tags.push(tag.to_owned());
                }
            }
        }
        if let Some(rem_arr) = args.get("removeTags").and_then(Value::as_array) {
            let rm: Vec<&str> = rem_arr.iter().filter_map(Value::as_str).collect();
            paper.tags.retain(|t| !rm.contains(&t.as_str()));
        }
        paper.updated_at = now_millis();
        normalize_paper(&mut paper);
        let title = paper.title.clone();
        self.upsert_paper_and_persist(paper);
        Some(format!("AI 已更新标签：{title}"))
    }

    /// 执行 `append_paper_note` 领域命令并新增关联笔记。
    fn exec_append_paper_note(&mut self, args: &Value) -> Option<String> {
        let pid_str = extract_paper_id(args)?;
        let content = args.get("content").and_then(Value::as_str)?.trim();
        if content.is_empty() {
            return None;
        }
        let title = args.get("title").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("AI 研读笔记");
        let pid = PaperId::new(pid_str.to_owned()).ok()?;
        let mut fx = DispatchEffects::default();
        self.handle_create_note(pid, title.to_owned(), content.to_owned(), &mut fx);
        Some(format!("AI 已追加笔记：{title}"))
    }

    /// 执行 `set_paper_status` 领域命令并更新文献阅读状态。
    fn exec_set_paper_status(&mut self, args: &Value) -> Option<String> {
        let pid_str = extract_paper_id(args)?;
        let status = args.get("status").and_then(Value::as_str)?.trim();
        let pid = PaperId::new(pid_str.to_owned()).ok()?;
        let mut fx = DispatchEffects::default();
        self.handle_set_status(&pid, status.to_owned(), &mut fx);
        Some(format!("AI 已更新阅读状态为 {status}"))
    }
}

/// 构造内置多服务商与模型预设清单（含本机 Ollama）。
pub(crate) fn default_provider_presets() -> Vec<AgentProviderPresetView> {
    vec![
        AgentProviderPresetView { label: "OpenAI · gpt-4o-mini".into(), provider_name: "OpenAI".into(), base_url: "https://api.openai.com/v1".into(), model: "gpt-4o-mini".into(), requires_key: true },
        AgentProviderPresetView { label: "OpenAI Responses · gpt-5-mini".into(), provider_name: "OpenAI".into(), base_url: "https://api.openai.com/v1/responses".into(), model: "gpt-5-mini".into(), requires_key: true },
        AgentProviderPresetView { label: "Anthropic · claude-sonnet-4".into(), provider_name: "Anthropic".into(), base_url: "https://api.anthropic.com".into(), model: "claude-sonnet-4-20250514".into(), requires_key: true },
        AgentProviderPresetView { label: "DeepSeek · deepseek-chat".into(), provider_name: "DeepSeek".into(), base_url: "https://api.deepseek.com/v1".into(), model: "deepseek-chat".into(), requires_key: true },
        AgentProviderPresetView { label: "Ollama 本地 · qwen2.5:7b".into(), provider_name: "Ollama".into(), base_url: "http://127.0.0.1:11434/v1".into(), model: "qwen2.5:7b".into(), requires_key: false },
    ]
}

/// 从环境变量读取可选初始服务商配置（未配置时保持空密钥以展示明确引导）。
fn load_initial_provider_from_env(fallback: &AgentProviderPresetView) -> (String, String, String) {
    let base = std::env::var("LITBOARD_AI_BASE_URL").or_else(|_| std::env::var("OPENAI_BASE_URL")).unwrap_or_else(|_| fallback.base_url.clone());
    let model = std::env::var("LITBOARD_AI_MODEL").unwrap_or_else(|_| fallback.model.clone());
    let key = std::env::var("LITBOARD_AI_API_KEY").or_else(|_| std::env::var("OPENAI_API_KEY")).unwrap_or_default();
    (base, model, key)
}

/// 按服务商名尝试读取环境变量中的 API Key。
pub(crate) fn env_key_for_provider(provider: &str) -> Option<String> {
    let var = match provider {
        "OpenAI" => "OPENAI_API_KEY",
        "Anthropic" => "ANTHROPIC_API_KEY",
        "DeepSeek" => "DEEPSEEK_API_KEY",
        _ => return None,
    };
    std::env::var(var).ok().filter(|v| !v.trim().is_empty())
}

/// 合并用户文本与已落盘多模态附件摘要。
pub(crate) fn compose_user_body(prompt: &str, saved: &[String]) -> String {
    let mut body = prompt.to_owned();
    if !saved.is_empty() {
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str(&saved.join("\n"));
    }
    body
}

/// 在后台线程中阻塞等待用户审批结果，同时每 50ms 响应 `CancelToken`。
pub(crate) fn wait_approval_signal(rx: &Receiver<bool>, cancel: &CancelToken) -> Result<bool, litboard_agent::AgentError> {
    loop {
        cancel.check()?;
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(decision) => return Ok(decision),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(false),
        }
    }
}

/// 安全触发 CPUI `Waker` 唤醒空闲主窗口重绘。
pub(crate) fn wake_cpui(slot: &Option<SharedWaker>) {
    if let Some(shared) = slot
        && let Ok(guard) = shared.lock()
        && let Some(waker) = guard.as_ref()
    {
        waker.wake();
    }
}

/// 从工具命令参数提取 `paperId`（兼容 `paper_id` / `id`）。
fn extract_paper_id(args: &Value) -> Option<&str> {
    args.get("paperId")
        .or_else(|| args.get("paper_id"))
        .or_else(|| args.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
