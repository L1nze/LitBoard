//! AI 助手运行时控制动作：停止生成、审批响应、上下文压缩、服务商/推理切换与历史批量删除。

#[path = "agent_session_actions.rs"]
mod session_actions;

use crate::agent_commands::env_key_for_provider;
use crate::ai_provider_probe::build_presets_from_settings;
use crate::cred_vault::{
    CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT, CRED_S2, cred_ai_provider_key,
};
use crate::live_enrich::EnrichCredentials;
use crate::note_advanced_ops::StaleActionMode;
use crate::research_bridge::build_view_from_research_db;
use crate::state::{AppState, DispatchEffects};
use litboard_agent::ApiDialect;
use litboard_integrations::JournalRankProvider;
use litboard_net::{UrlPolicy, validate_url};
use litboard_ui::AgentAction;

/// 仅向对应官方主机使用环境凭据。
fn matching_env_key(name: &str, base_url: &str) -> Option<String> {
    let url = validate_url(base_url, UrlPolicy::HttpsOrLocalhost).ok()?;
    let host = match name { "OpenAI" => "api.openai.com", "Anthropic" => "api.anthropic.com", "DeepSeek" => "api.deepseek.com", _ => return None };
    (url.scheme == "https" && url.host == host).then(|| env_key_for_provider(name)).flatten()
}

impl AppState {
    /// 将设置中心落盘的全部 AI 服务商、模型列表、默认模型、权限档位与加密凭据同步至对话面板与运行时。
    pub(crate) fn sync_settings_ai_to_agent_bridge(&mut self) {
        self.view.agent.show_suggestions = self.settings.show_suggestions;
        self.sync_agent_permissions();
        self.sync_agent_provider();
    }

    /// 立即将权限变更传给正在执行的工具。
    fn sync_agent_permissions(&mut self) {
        self.permission_mode = match self.settings.permission_mode.as_str() {
            "ask" => litboard_agent::PermissionMode::Ask,
            "full" => litboard_agent::PermissionMode::Full,
            _ => litboard_agent::PermissionMode::Auto,
        };
        self.agent_bridge.update_permission(self.permission_mode);
        self.view.agent.permission_mode = crate::tools_bridge::permission_mode_label(self.permission_mode).into();
    }

    /// 从当前配置同步聊天服务和可选模型。
    fn sync_agent_provider(&mut self) {
        let (presets, active_idx) = build_presets_from_settings(&self.settings);
        if !presets.is_empty() {
            self.agent_bridge.provider.presets = presets;
            self.agent_bridge.provider.active_preset = active_idx;
        }
        let Some(provider) = self.settings.providers.iter()
            .find(|p| p.id == self.settings.active_provider_id)
            .or_else(|| self.settings.providers.first()).cloned()
        else { return };
        let model = if !self.settings.active_model.trim().is_empty() {
            self.settings.active_model.clone()
        } else { provider.models.first().cloned().unwrap_or_else(|| "gpt-4o-mini".into()) };
        let key = if validate_url(&provider.base_url, UrlPolicy::HttpsOrLocalhost).is_ok() {
            self.credentials.get(&cred_ai_provider_key(&provider.id)).ok().flatten()
                .or_else(|| matching_env_key(&provider.name, &provider.base_url)).unwrap_or_default()
        } else { String::new() };
        let dialect = match provider.protocol.as_str() {
            "anthropic" => Some(ApiDialect::Messages),
            "openai_responses" => Some(ApiDialect::Responses),
            "openai_chat" => Some(ApiDialect::Chat),
            _ => None,
        };
        self.configure_agent_provider(provider.base_url, key, model, dialect);
    }

    /// 合并后台 `/models` 拉取结果到指定服务商、落盘并同步至对话面板模型列表。
    pub(crate) fn on_ai_models_fetched(&mut self, idx: usize, res: Result<Vec<String>, String>, fx: &mut DispatchEffects) {
        match res {
            Ok(fetched) => {
                let mut next = self.settings.clone();
                let mut added = 0usize;
                if let Some(p) = next.providers.get_mut(idx) {
                    for m in fetched {
                        if !p.models.contains(&m) { p.models.push(m); added += 1; }
                    }
                }
                if let Err(err) = crate::settings_webdav::save_portable_settings(&self.settings_rt.config_dir, &self.settings, &mut next, self.credentials.as_ref()) {
                    self.view.settings.ai_test_status = err.clone(); fx.toast = Some(err); return;
                }
                self.settings = next;
                self.view.settings = crate::settings_projection::project_settings_view(&self.settings, self.credentials.as_ref(), &self.view.settings);
                self.sync_settings_ai_to_agent_bridge();
                let msg = format!("模型拉取完成：新增 {added} 个模型（已同步至对话面板）");
                self.view.settings.ai_test_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => {
                self.view.settings.ai_test_status = err.clone();
                fx.toast = Some(err);
            }
        }
    }

    /// 组装当前设置对应的在线补全凭据。
    fn build_enrich_credentials(&self) -> EnrichCredentials {
        let is_easy = self.settings.rank_provider.eq_ignore_ascii_case("easyscholar");
        let (journal_provider, rank_key_name) = if is_easy {
            (JournalRankProvider::EasyScholar, CRED_RANK_EASYSCHOLAR)
        } else {
            (JournalRankProvider::SciGreat, CRED_RANK_SCIGREAT)
        };
        EnrichCredentials {
            openalex_email: self.settings.openalex_email.clone(),
            openalex_api_key: self.credentials.get(CRED_OPENALEX).ok().flatten().unwrap_or_default(),
            s2_api_key: self.credentials.get(CRED_S2).ok().flatten().unwrap_or_default(),
            journal_provider,
            journal_api_key: self.credentials.get(rank_key_name).ok().flatten().unwrap_or_default(),
        }
    }

    /// 同步学术检索与分区凭据并按需触发补查。
    pub(crate) fn sync_settings_integrations_to_runtime(&mut self) {
        let creds = self.build_enrich_credentials();
        self.set_enrich_credentials(creds);
    }

    /// 静默水合学术检索与分区凭据，不触发补查。
    pub(crate) fn sync_settings_integrations_to_runtime_quiet(&mut self) {
        let creds = self.build_enrich_credentials();
        self.integrations.enrich.hydrate_credentials(creds);
    }

    /// 分发 AI 助手与会话交互动作。
    pub(crate) fn dispatch_agent_action(&mut self, action: AgentAction, fx: &mut DispatchEffects) {
        match action {
            AgentAction::StopGeneration => self.stop_agent_generation(fx),
            AgentAction::CompactContext => self.compact_active_agent_session(fx),
            AgentAction::ApproveToolCall(id) => self.respond_agent_approval(&id, true, fx),
            AgentAction::DenyToolCall(id) => self.respond_agent_approval(&id, false, fx),
            AgentAction::SaveDestination(id, choice) => self.choose_summary_location(&id, choice, fx),
            AgentAction::ResumeResearchPlan => self.resume_research_plan(fx),
            AgentAction::SelectProviderPreset(idx) => self.select_provider_preset(idx, fx),
            AgentAction::ApplyQuickProviderConfig { base_url, model, api_key } => {
                self.apply_quick_provider_config(base_url, model, api_key, fx);
            }
            AgentAction::CycleReasoningEffort => self.cycle_reasoning_effort(),
            AgentAction::DeleteSessions(ids) => self.delete_agent_sessions(&ids, fx),
            AgentAction::RenameSession { session_id, new_title } => self.rename_agent_session(&session_id, &new_title, fx),
            AgentAction::ForkSession(sid) => self.fork_agent_session_full(&sid, fx),
            AgentAction::ForkSessionAt(idx) => self.fork_agent_session_at(idx, fx),
            AgentAction::Message(action) => self.handle_agent_message_action(action, fx),
            AgentAction::EnqueueSteering(text) => self.enqueue_agent_steering(text, fx),
            AgentAction::RemoveSteering(idx) => {
                if idx < self.view.agent.pending_steering.len() { self.view.agent.pending_steering.remove(idx); }
            }
            AgentAction::ClearSteering => self.view.agent.pending_steering.clear(),
            AgentAction::OpenCitationGraph => self.open_citation_graph(fx),
            AgentAction::CollectGraphWork(wid) => self.collect_single_research_work(&wid, fx),
            AgentAction::ToggleContextChip(key) => self.toggle_context_chip(&key, fx),
            notes => self.dispatch_note_link_action(notes, fx),
        }
    }

    /// 同步下一档推理强度。
    fn cycle_reasoning_effort(&mut self) {
        let next = self.agent_bridge.provider.reasoning_effort.next();
        self.agent_bridge.provider.reasoning_effort = next;
        self.view.agent.reasoning_effort = next;
    }

    /// 分发笔记、摘录和文件链接动作。
    fn dispatch_note_link_action(&mut self, action: AgentAction, fx: &mut DispatchEffects) {
        match action {
            AgentAction::JumpToLitboardLink(url) => self.jump_to_litboard_link(&url, fx),
            AgentAction::JumpToExcerpt(marker) => self.jump_to_legacy_excerpt(&marker, fx),
            AgentAction::SyncAdvancedNotes => self.sync_advanced_notes(),
            AgentAction::BeginInlineNoteEdit { paper_id, note_id } => { self.begin_inline_note_edit(paper_id.as_ref(), &note_id, fx); }
            AgentAction::FinishInlineNoteEdit => self.finish_inline_note_edit(fx),
            AgentAction::SaveNewPaperNote => { self.flush_new_paper_note(fx); }
            AgentAction::CreateTopicNote { title, content } => self.handle_create_topic_note(title, content, fx),
            AgentAction::UpdateNote { note_id, title, content } => self.handle_update_note(&note_id, title, content, fx),
            AgentAction::DeleteNote(note_id) => self.handle_delete_note(&note_id, fx),
            AgentAction::AdoptStaleExcerpt { note_id, annotation_id } => self.handle_stale_excerpt_action(&note_id, &annotation_id, StaleActionMode::Adopt, fx),
            AgentAction::KeepStaleExcerpt { note_id, annotation_id } => self.handle_stale_excerpt_action(&note_id, &annotation_id, StaleActionMode::Keep, fx),
            AgentAction::RemoveStaleExcerpt { note_id, annotation_id } => self.handle_stale_excerpt_action(&note_id, &annotation_id, StaleActionMode::Remove, fx),
            _ => unreachable!("非笔记或链接动作"),
        }
    }

    /// 触发当前生成任务的 `CancelToken` 立即中止。
    fn stop_agent_generation(&mut self, fx: &mut DispatchEffects) {
        let lang = self.view.language;
        if self.agent_bridge.cancel_active() {
            self.view.agent.status_text = litboard_ui::research_view::t(lang, "正在停止…", "Stopping…").into();
            self.view.agent.pending_approval = None;
            fx.toast = Some(litboard_ui::research_view::t(lang, "已发送停止信号", "Stop requested").into());
        }
    }

    /// 拒绝过期审批，避免放行另一笔写入。
    fn respond_agent_approval(&mut self, id: &str, approved: bool, fx: &mut DispatchEffects) {
        use litboard_ui::research_view::t;
        let lang = self.view.language;
        if self.respond_summary_approval(id, approved, fx) { return; }
        if !self.view.agent.pending_approval.as_ref().is_some_and(|a| a.id == id) {
            fx.toast = Some(t(lang, "该审批已失效", "This approval request has expired").into());
            return;
        }
        self.view.agent.pending_approval = None;
        fx.toast = Some(if self.agent_bridge.send_approval(approved) {
            if approved { t(lang, "已批准写入工具执行", "Tool call approved") } else { t(lang, "已拒绝写入工具执行", "Tool call denied") }
        } else { t(lang, "该审批已结束", "This approval request has ended") }.into());
    }

    /// 切换服务商与模型预设，优先双向写回设置中心。
    fn select_provider_preset(&mut self, idx: usize, fx: &mut DispatchEffects) {
        let Some(preset) = self.agent_bridge.provider.presets.get(idx).cloned() else { return };
        if let Some(prov) = self.settings.providers.iter().find(|p| p.base_url == preset.base_url && p.name == preset.provider_name)
            .or_else(|| self.settings.providers.iter().find(|p| p.base_url == preset.base_url))
        {
            let mut next = self.settings.clone();
            next.active_provider_id = prov.id.clone();
            next.active_model = preset.model.clone();
            if let Err(err) = crate::settings_webdav::save_portable_settings(&self.settings_rt.config_dir, &self.settings, &mut next, self.credentials.as_ref()) {
                self.view.settings.save_status = err.clone(); fx.toast = Some(err); return;
            }
            self.settings = next;
            self.view.settings.active_provider_id.clone_from(&self.settings.active_provider_id);
            self.view.settings.active_model.clone_from(&self.settings.active_model);
            self.sync_settings_ai_to_agent_bridge();
            fx.toast = Some(format!("已切换至 {}", preset.label));
            return;
        }
        self.agent_bridge.provider.active_preset = idx;
        self.agent_bridge.provider.base_url = preset.base_url.clone();
        self.agent_bridge.provider.model = preset.model.clone();
        self.agent_bridge.provider.explicit_dialect = None;
        self.agent_bridge.provider.api_key = if preset.requires_key {
            matching_env_key(&preset.provider_name, &preset.base_url).unwrap_or_default()
        } else {
            String::new()
        };
        self.agent_bridge.provider.sync_to_view(&mut self.view.agent);
        fx.toast = Some(format!("已切换至 {}", preset.label));
    }

    /// 应用快捷配置面板填入的自定义 Base URL、模型名与 API Key。
    fn apply_quick_provider_config(
        &mut self,
        base_url: String,
        model: String,
        api_key: String,
        fx: &mut DispatchEffects,
    ) {
        if let Err(err) = validate_url(&base_url, UrlPolicy::HttpsOrLocalhost) {
            fx.toast = Some(format!("服务商地址无效：{err}"));
            return;
        }
        self.agent_bridge.provider.base_url = base_url;
        if !model.is_empty() {
            self.agent_bridge.provider.model = model;
        }
        self.agent_bridge.provider.api_key = api_key;
        self.agent_bridge.provider.explicit_dialect = None;
        self.agent_bridge.provider.sync_to_view(&mut self.view.agent);
        self.view.agent.quick_api_key.clear();
        fx.toast = Some(format!(
            "已应用 {} · {}",
            self.agent_bridge.provider.display_provider(),
            self.agent_bridge.provider.model
        ));
    }

    /// 打开纯 Rust 三栏引文网络视图（若当前尚未构建图则从调研库即时构建）。
    fn open_citation_graph(&mut self, fx: &mut DispatchEffects) {
        use litboard_ui::research_view::t;
        let lang = self.view.language;
        if self.view.graph_view.nodes.is_empty()
            && let Some(db) = &self.research_db
            && let Some(built) = build_view_from_research_db(db, t(lang, "文献引文网络", "Citation graph"))
        {
            self.view.graph_view = built;
        }
        if self.view.graph_view.nodes.is_empty() {
            fx.toast = Some(t(lang, "调研库暂无可绘图的文献引用关系", "No citations available in the research database").into());
            return;
        }
        self.view.graph_view.open = true;
    }

    /// 将引文网络中选中的单篇调研文献收入正式主文献库。
    fn collect_single_research_work(&mut self, work_id: &str, fx: &mut DispatchEffects) {
        use litboard_ui::research_view::t;
        let lang = self.view.language;
        fx.toast = Some(match self.collect_research_works_into_library(&[work_id.to_owned()], None) {
            Ok(added) if added > 0 => t(lang, "已将该篇文献收入正式主文献库", "Paper saved to the library").into(),
            Ok(_) => t(lang, "主库中已存在该文献", "This paper is already in the library").into(),
            Err(err) => err,
        });
    }
}
