//! AI 写入工具领域命令执行（`CommandEnvelope` -> 工作区持久化）与服务商预设/环境辅助。

use crate::runner::SharedWaker;
use litboard_agent::{ApiDialect, provider_label};
use litboard_net::{CancelToken, UrlPolicy, validate_url};
use litboard_ui::{AgentProviderPresetView, AgentReasoningEffort};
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

#[path = "agent_web_snapshot.rs"]
mod web_snapshot;
#[path = "agent_domain_writes.rs"]
mod domain_writes;
#[path = "agent_research_collection.rs"]
pub(crate) mod research_collection;
#[path = "agent_pdf_intake.rs"]
pub(crate) mod pdf_intake;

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

/// 论文精读、计划恢复及保存的会话提示。
pub(crate) const RESEARCH_FILE_PROMPT: &str = concat!(
    " 精读先核对论文身份与正文范围。正式库用 summarize_paper 按 nextCall 续读，",
    "调研库用 read_work_fulltext，上传稿用 read_session_file。摘要或部分正文须写明覆盖范围。",
    "按研究问题、方法、结果和局限写成 Markdown，主要结论附页码、章节或图表依据。",
    "普通总结先完整展示，末尾另起一行问‘是否保存？’。仅在用户明确要求保存或答应后调用 edit_file。",
    "保存上一份答复用 contentFrom=previous_answer。只传用户指定的 path；",
    "可核验的单篇论文用 paperId 挂为附件，无确定目的地时省略位置，由界面询问。拒绝或取消后停止请求。",
    "继续计划先读 read_research_plan，按真实依赖执行未完成步骤，核对待核验回执和附件，避免重复写入。"
);

/// 合并用户文本与已落盘多模态附件摘要。
pub(crate) fn compose_user_body(prompt: &str, saved: &[String]) -> String {
    if saved.is_empty() { return prompt.to_owned(); }
    if prompt.is_empty() { return saved.join("\n"); }
    format!("{prompt}\n{}", saved.join("\n"))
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
    if let Some(shared) = slot && let Ok(guard) = shared.lock() && let Some(waker) = guard.as_ref() {
        waker.wake();
    }
}
