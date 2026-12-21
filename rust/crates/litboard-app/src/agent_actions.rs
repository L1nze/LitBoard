//! AI 助手运行时控制动作：停止生成、审批响应、上下文压缩、服务商/推理切换与历史批量删除。

use crate::agent_commands::env_key_for_provider;
use crate::ai_provider_probe::build_presets_from_settings;
use crate::cred_vault::{
    CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT, CRED_S2, cred_ai_provider_key,
};
use crate::live_enrich::EnrichCredentials;
use crate::note_advanced_ops::StaleActionMode;
use crate::research_bridge::build_view_from_research_db;
use crate::state::{AppState, DispatchEffects};
use litboard_agent::{ApiDialect, compact_session_with_archive};
use litboard_integrations::JournalRankProvider;
use litboard_net::{UrlPolicy, validate_url};
use litboard_ui::AgentAction;

impl AppState {
    /// 将设置中心落盘的全部 AI 服务商、模型列表、默认模型、权限档位与加密凭据同步至对话面板与运行时。
    pub(crate) fn sync_settings_ai_to_agent_bridge(&mut self) {
        self.permission_mode = match self.settings.permission_mode.as_str() {
            "ask" => litboard_agent::PermissionMode::Ask,
            "full" => litboard_agent::PermissionMode::Full,
            _ => litboard_agent::PermissionMode::Auto,
        };
        self.view.agent.permission_mode = crate::tools_bridge::permission_mode_label(self.permission_mode).into();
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
        let key = self.credentials.get(&cred_ai_provider_key(&provider.id)).ok().flatten()
            .or_else(|| env_key_for_provider(&provider.name)).unwrap_or_default();
        let dialect = match provider.protocol.as_str() {
            "anthropic" => Some(ApiDialect::Messages),
            "openai_responses" => Some(ApiDialect::Responses),
            "openai_chat" => Some(ApiDialect::Chat),
            _ => None,
        };
        if !provider.base_url.trim().is_empty() {
            self.configure_agent_provider(provider.base_url, key, model, dialect);
        }
    }

    /// 合并后台 `/models` 拉取结果到指定服务商、落盘并同步至对话面板模型列表。
    pub(crate) fn on_ai_models_fetched(&mut self, idx: usize, res: Result<Vec<String>, String>, fx: &mut DispatchEffects) {
        match res {
            Ok(fetched) => {
                let mut added = 0usize;
                if let Some(p) = self.settings.providers.get_mut(idx) {
                    for m in fetched {
                        if !p.models.contains(&m) { p.models.push(m); added += 1; }
                    }
                }
                let _ = crate::app_settings::save_settings_atomic(&self.settings_rt.config_dir, &self.settings);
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

    /// 将设置中心落盘的学术检索与期刊分区凭据同步至在线补全和 OA PDF 运行时。
    pub(crate) fn sync_settings_integrations_to_runtime(&mut self) {
        let is_easy = self.settings.rank_provider.eq_ignore_ascii_case("easyscholar");
        let journal_provider = if is_easy {
            JournalRankProvider::EasyScholar
        } else {
            JournalRankProvider::SciGreat
        };
        let rank_key_name = if is_easy { CRED_RANK_EASYSCHOLAR } else { CRED_RANK_SCIGREAT };
        let creds = EnrichCredentials {
            openalex_email: self.settings.openalex_email.clone(),
            openalex_api_key: self.credentials.get(CRED_OPENALEX).ok().flatten().unwrap_or_default(),
            s2_api_key: self.credentials.get(CRED_S2).ok().flatten().unwrap_or_default(),
            journal_provider,
            journal_api_key: self.credentials.get(rank_key_name).ok().flatten().unwrap_or_default(),
        };
        self.set_enrich_credentials(creds);
    }

    /// 分发 AI 助手扩展交互动作（停止、审批、压缩、模型/推理切换与历史批量删除）。
    pub(crate) fn dispatch_agent_action(&mut self, action: AgentAction, fx: &mut DispatchEffects) {
        match action {
            AgentAction::StopGeneration => self.stop_agent_generation(fx),
            AgentAction::CompactContext => self.compact_active_agent_session(fx),
            AgentAction::ApproveToolCall(id) => self.respond_agent_approval(&id, true, fx),
            AgentAction::DenyToolCall(id) => self.respond_agent_approval(&id, false, fx),
            AgentAction::SelectProviderPreset(idx) => self.select_provider_preset(idx, fx),
            AgentAction::ApplyQuickProviderConfig { base_url, model, api_key } => {
                self.apply_quick_provider_config(base_url, model, api_key, fx);
            }
            AgentAction::CycleReasoningEffort => {
                let next = self.agent_bridge.provider.reasoning_effort.next();
                self.agent_bridge.provider.reasoning_effort = next;
                self.view.agent.reasoning_effort = next;
                fx.toast = Some(format!("推理强度：{}", next.label()));
            }
            AgentAction::DeleteSessions(ids) => self.delete_agent_sessions(&ids, fx),
            AgentAction::RenameSession { session_id, new_title } => self.rename_agent_session(&session_id, &new_title, fx),
            AgentAction::ForkSession(sid) => self.fork_agent_session_full(&sid, fx),
            AgentAction::ForkSessionAt(idx) => self.fork_agent_session_at(idx, fx),
            AgentAction::EnqueueSteering(text) => self.enqueue_agent_steering(text, fx),
            AgentAction::RemoveSteering(idx) => {
                if idx < self.view.agent.pending_steering.len() { self.view.agent.pending_steering.remove(idx); }
            }
            AgentAction::ClearSteering => self.view.agent.pending_steering.clear(),
            AgentAction::OpenCitationGraph => self.open_citation_graph(fx),
            AgentAction::CollectGraphWork(wid) => self.collect_single_research_work(&wid, fx),
            AgentAction::ToggleContextChip(key) => self.toggle_context_chip(&key, fx),
            AgentAction::JumpToLitboardLink(url) => self.jump_to_litboard_link(&url, fx),
            AgentAction::SyncAdvancedNotes => self.sync_advanced_notes(),
            AgentAction::CreateTopicNote { title, content } => self.handle_create_topic_note(title, content, fx),
            AgentAction::UpdateNote { note_id, title, content } => self.handle_update_note(&note_id, title, content, fx),
            AgentAction::DeleteNote(note_id) => self.handle_delete_note(&note_id, fx),
            AgentAction::AdoptStaleExcerpt { note_id, annotation_id } => self.handle_stale_excerpt_action(&note_id, &annotation_id, StaleActionMode::Adopt, fx),
            AgentAction::KeepStaleExcerpt { note_id, annotation_id } => self.handle_stale_excerpt_action(&note_id, &annotation_id, StaleActionMode::Keep, fx),
            AgentAction::RemoveStaleExcerpt { note_id, annotation_id } => self.handle_stale_excerpt_action(&note_id, &annotation_id, StaleActionMode::Remove, fx),
        }
    }

    /// 触发当前生成任务的 `CancelToken` 立即中止。
    fn stop_agent_generation(&mut self, fx: &mut DispatchEffects) {
        if self.agent_bridge.cancel_active() {
            self.view.agent.status_text = "正在停止…".into();
            self.view.agent.pending_approval = None;
            fx.toast = Some("已发送停止信号".into());
        }
    }

    /// 将用户「批准本次 / 拒绝」决策回传给阻塞等待的后台工具线程。
    fn respond_agent_approval(&mut self, id: &str, approved: bool, fx: &mut DispatchEffects) {
        if self.view.agent.pending_approval.as_ref().is_some_and(|a| a.id == id) {
            self.view.agent.pending_approval = None;
        }
        if self.agent_bridge.send_approval(approved) {
            fx.toast = Some(if approved { "已批准写入工具执行" } else { "已拒绝写入工具执行" }.into());
        }
    }

    /// 手动压缩当前会话上下文，同时将完整原文保留到历史存档。
    fn compact_active_agent_session(&mut self, fx: &mut DispatchEffects) {
        let Some(sid) = self.view.agent.active_session_id.clone() else { return };
        match compact_session_with_archive(&self.agent_store, &sid, 4) {
            Ok(Some((_, res))) => {
                self.view.agent.total_tokens = res.after_tokens;
                self.refresh_agent_panel(Some(&sid));
                fx.toast = Some(format!("已压缩上下文：{} → {} tok（原文已存档）", res.before_tokens, res.after_tokens));
            }
            Ok(None) => fx.toast = Some("当前对话较短，无需压缩".into()),
            Err(err) => fx.toast = Some(format!("上下文压缩失败：{err}")),
        }
    }

    /// 切换服务商与模型预设：优先双向写回设置中心并读取本机加密凭据，保证两处 100% 同步。
    fn select_provider_preset(&mut self, idx: usize, fx: &mut DispatchEffects) {
        let Some(preset) = self.agent_bridge.provider.presets.get(idx).cloned() else { return };
        if let Some(prov) = self.settings.providers.iter().find(|p| p.base_url == preset.base_url && p.name == preset.provider_name)
            .or_else(|| self.settings.providers.iter().find(|p| p.base_url == preset.base_url))
        {
            self.settings.active_provider_id = prov.id.clone();
            self.settings.active_model = preset.model.clone();
            self.view.settings.active_provider_id = prov.id.clone();
            self.view.settings.active_model = preset.model.clone();
            let _ = crate::app_settings::save_settings_atomic(&self.settings_rt.config_dir, &self.settings);
            self.sync_settings_ai_to_agent_bridge();
            fx.toast = Some(format!("已切换至 {}", preset.label));
            return;
        }
        self.agent_bridge.provider.active_preset = idx;
        self.agent_bridge.provider.base_url = preset.base_url.clone();
        self.agent_bridge.provider.model = preset.model.clone();
        self.agent_bridge.provider.explicit_dialect = None;
        if !preset.requires_key {
            self.agent_bridge.provider.api_key.clear();
        } else if let Some(env_key) = env_key_for_provider(&preset.provider_name) {
            self.agent_bridge.provider.api_key = env_key;
        }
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

    /// 批量删除历史会话并刷新面板状态。
    fn delete_agent_sessions(&mut self, ids: &[String], fx: &mut DispatchEffects) {
        match self.agent_store.delete_many(ids) {
            Ok(n) => {
                let keep = self.view.agent.active_session_id.clone().filter(|id| !ids.contains(id));
                self.refresh_agent_panel(keep.as_deref());
                fx.toast = Some(format!("已删除 {n} 个历史会话"));
            }
            Err(err) => fx.toast = Some(format!("删除会话失败：{err}")),
        }
    }

    /// 行内重命名指定历史会话标题并刷新列表。
    fn rename_agent_session(&mut self, sid: &str, new_title: &str, fx: &mut DispatchEffects) {
        let trimmed = new_title.trim();
        if trimmed.is_empty() { return; }
        match self.agent_store.rename(sid, trimmed) {
            Ok(entry) => {
                let keep = self.view.agent.active_session_id.clone();
                self.refresh_agent_panel(keep.as_deref());
                fx.toast = Some(format!("已重命名为「{}」", entry.title));
            }
            Err(err) => fx.toast = Some(format!("重命名失败：{err}")),
        }
    }

    /// 完整分叉指定历史会话（保留全部工具调用配对）并切换至新分支。
    fn fork_agent_session_full(&mut self, sid: &str, fx: &mut DispatchEffects) {
        let title = self.view.agent.sessions.iter().find(|s| s.id == sid)
            .map(|s| format!("{} (分支)", s.title)).unwrap_or_else(|| "分支会话".into());
        match self.agent_store.fork(sid, Some(&title), None) {
            Ok((entry, _)) => {
                self.refresh_agent_panel(Some(&entry.id));
                fx.toast = Some(format!("已创建分支会话「{}」", entry.title));
            }
            Err(err) => fx.toast = Some(format!("创建分支失败：{err}")),
        }
    }

    /// 生成中向 Steering 队列追加补充要求（不打断当前流；若已空闲则直接发送）。
    fn enqueue_agent_steering(&mut self, text: String, fx: &mut DispatchEffects) {
        let trimmed = text.trim().to_owned();
        if trimmed.is_empty() { return; }
        if !self.agent_bridge.is_running() {
            self.start_agent_turn(&trimmed, fx);
            return;
        }
        if self.view.agent.pending_steering.len() >= 8 {
            fx.toast = Some("排队补充要求已达上限（8 条）".into());
            return;
        }
        self.view.agent.pending_steering.push(trimmed);
        fx.toast = Some(format!("已加入排队（共 {} 条，当前轮结束后自动接续）", self.view.agent.pending_steering.len()));
    }

    /// 从当前会话指定消息下标分叉创建独立子会话并切换过去。
    fn fork_agent_session_at(&mut self, msg_idx: usize, fx: &mut DispatchEffects) {
        let Some(sid) = self.view.agent.active_session_id.clone() else { return };
        let title = self.view.agent.sessions.iter().find(|s| s.id == sid)
            .map(|s| format!("{} (分叉)", s.title)).unwrap_or_else(|| "分叉会话".into());
        match self.agent_store.fork(&sid, Some(&title), Some(msg_idx)) {
            Ok((entry, _)) => {
                self.refresh_agent_panel(Some(&entry.id));
                fx.toast = Some(format!("已从第 {} 条消息分叉新会话", msg_idx + 1));
            }
            Err(err) => fx.toast = Some(format!("会话分叉失败：{err}")),
        }
    }

    /// 打开纯 Rust 三栏引文网络视图（若当前尚未构建图则从调研库即时构建）。
    fn open_citation_graph(&mut self, fx: &mut DispatchEffects) {
        if self.view.graph_view.nodes.is_empty()
            && let Some(db) = &self.research_db
            && let Some(built) = build_view_from_research_db(db, "文献引文网络")
        {
            self.view.graph_view = built;
        }
        if self.view.graph_view.nodes.is_empty() {
            fx.toast = Some("调研库暂无可绘图的文献引用关系".into());
            return;
        }
        self.view.graph_view.open = true;
    }

    /// 将引文网络中选中的单篇调研文献收入正式主文献库。
    fn collect_single_research_work(&mut self, work_id: &str, fx: &mut DispatchEffects) {
        let added = self.collect_research_works_into_library(&[work_id.to_owned()], None);
        fx.toast = Some(if added > 0 { "已将该篇文献收入正式主文献库" } else { "主库中已存在或未找到该文献" }.into());
    }
}
