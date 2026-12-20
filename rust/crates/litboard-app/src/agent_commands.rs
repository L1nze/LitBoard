//! AI 写入工具领域命令执行（`CommandEnvelope` -> 工作区持久化）与服务商预设/环境辅助。

use crate::actions_library::now_millis;
use crate::runner::SharedWaker;
use crate::state::{AppState, DispatchEffects};
use litboard_agent::{ApiDialect, fetch_oa_pdf, provider_label};
use litboard_model::{PaperSnapshot, normalize_paper};
use litboard_net::{CancelToken, LiveHttpClient, UrlPolicy, validate_url};
use litboard_protocol::{AttachmentSnapshot, CommandEnvelope};
use litboard_types::{AttachmentId, PaperId};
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
            "library:collect-papers" => self.exec_collect_papers(args),
            "library:download-pdfs" => self.exec_download_pdfs(args),
            "library:add-pdfs-to-folder" => self.exec_add_pdfs_to_folder(args),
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

    /// 执行 `collect_papers` 领域命令：从调研库批量收入正式主文献库。
    fn exec_collect_papers(&mut self, args: &Value) -> Option<String> {
        let ids: Vec<String> = args.get("workIds").and_then(Value::as_array)?
            .iter().filter_map(Value::as_str).map(str::to_owned).collect();
        let folder = args.get("folderId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let added = self.collect_research_works_into_library(&ids, folder);
        Some(format!("AI 已将 {added} 篇调研文献收入正式主库"))
    }

    /// 将指定 `work_ids` 从 `SharedResearchDb` 规范化转换为 `PaperSnapshot` 并持久化到主库。
    pub(crate) fn collect_research_works_into_library(&mut self, work_ids: &[String], folder_id: Option<&str>) -> usize {
        let Some(db) = self.research_db.clone() else { return 0 };
        let works = db.with_db(|d| d.get_works(work_ids)).unwrap_or_default();
        let mut added = 0usize;
        for w in works {
            let dup = self.workspace_ref().papers.iter().any(|p| p.deleted_at.is_none()
                && ((!w.doi.is_empty() && p.doi.eq_ignore_ascii_case(&w.doi)) || p.title.eq_ignore_ascii_case(&w.title)));
            if dup { continue; }
            let now = now_millis();
            let id = PaperId::new(format!("p_res_{now}_{}", self.next_seq())).expect("id");
            let mut p: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{}"}}"#, id.as_str())).expect("paper");
            p.title = w.title;
            p.authors = w.authors.into_iter().map(|a| a.name).collect();
            p.year = w.year.map(i64::from);
            p.venue = w.source_name;
            p.doi = w.doi;
            p.abstract_text = w.abstract_text;
            if let Some(fid) = folder_id { p.folder_ids.push(fid.to_owned()); }
            p.added_at = now;
            p.updated_at = now;
            normalize_paper(&mut p);
            self.upsert_paper_and_persist(p);
            added += 1;
        }
        added
    }

    /// 执行 `download_pdfs` 领域命令：经安全客户端下载 OA PDF 并挂接至主库文献。
    fn exec_download_pdfs(&mut self, args: &Value) -> Option<String> {
        let items = args.get("items").and_then(Value::as_array)?;
        let dest = self.library_dir.clone().unwrap_or_else(|| std::env::temp_dir().join("litboard-pdfs")).join("attachments");
        let client = LiveHttpClient::for_llm();
        let cancel = CancelToken::new();
        let mut ok_count = 0usize;
        for item in items.iter().take(5) {
            let (Some(url), Some(title)) = (item.get("url").and_then(Value::as_str), item.get("title").and_then(Value::as_str)) else { continue };
            if let Ok(pdf) = fetch_oa_pdf(&client, url, &dest, title, false, &cancel) {
                if let Some(pid) = item.get("paperId").and_then(Value::as_str)
                    && let Some(mut paper) = self.workspace_ref().papers.iter().find(|p| p.id.as_str() == pid).cloned()
                {
                    let att_id = AttachmentId::new(format!("att_dl_{}", self.next_seq())).expect("att");
                    paper.attachments.push(AttachmentSnapshot {
                        id: att_id, kind: "pdf".into(), file_name: pdf.file_name, path: pdf.path.to_string_lossy().into_owned(),
                        fingerprint: String::new(), cloud_name: String::new(), sync_signature: String::new(),
                        source_library_id: String::new(), zotero_key: None, cloud_hash: None, cloud_size: None, added_at: now_millis(),
                    });
                    paper.updated_at = now_millis();
                    normalize_paper(&mut paper);
                    self.upsert_paper_and_persist(paper);
                }
                ok_count += 1;
            }
        }
        Some(format!("AI 已安全下载 {ok_count} 份 OA PDF"))
    }

    /// 执行 `add_pdfs_to_folder` 领域命令：批量归入指定文件夹。
    fn exec_add_pdfs_to_folder(&mut self, args: &Value) -> Option<String> {
        let folder = args.get("folderId").and_then(Value::as_str)?.trim().to_owned();
        let ids = args.get("paperIds").and_then(Value::as_array)?;
        let mut count = 0usize;
        for pid_str in ids.iter().filter_map(Value::as_str) {
            if let Ok(pid) = PaperId::new(pid_str.to_owned()) {
                let mut fx = DispatchEffects::default();
                self.handle_assign_folder(&pid, folder.clone(), &mut fx);
                count += 1;
            }
        }
        Some(format!("AI 已将 {count} 篇文献归入文件夹"))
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

/// 从工具命令参数提取 `paperId`（兼容 `paper_id` / `id`）。
fn extract_paper_id(args: &Value) -> Option<&str> {
    ["paperId", "paper_id", "id"].iter().find_map(|k| args.get(*k).and_then(Value::as_str)).map(str::trim).filter(|s| !s.is_empty())
}
