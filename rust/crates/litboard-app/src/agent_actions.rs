//! AI 助手运行时控制动作：停止生成、审批响应、上下文压缩、服务商/推理切换与历史批量删除。

use crate::agent_commands::env_key_for_provider;
use crate::cred_vault::cred_ai_provider_key;
use crate::state::{AppState, DispatchEffects};
use litboard_agent::{ApiDialect, compact_session_with_archive};
use litboard_net::{UrlPolicy, validate_url};
use litboard_ui::AgentAction;

impl AppState {
    /// 将设置中心落盘的当前 AI 服务商、模型、协议与加密凭据同步至实时流式运行时。
    pub(crate) fn sync_settings_ai_to_agent_bridge(&mut self) {
        let Some(provider) = self
            .settings
            .providers
            .iter()
            .find(|p| p.id == self.settings.active_provider_id)
            .or_else(|| self.settings.providers.first())
            .cloned()
        else {
            return;
        };
        let model = if !self.settings.active_model.trim().is_empty() {
            self.settings.active_model.clone()
        } else {
            provider.models.first().cloned().unwrap_or_else(|| "gpt-4o-mini".into())
        };
        let key = self
            .credentials
            .get(&cred_ai_provider_key(&provider.id))
            .ok()
            .flatten()
            .or_else(|| env_key_for_provider(&provider.name))
            .unwrap_or_default();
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

    /// 切换内置服务商与模型预设并尝试匹配对应环境变量密钥。
    fn select_provider_preset(&mut self, idx: usize, fx: &mut DispatchEffects) {
        let Some(preset) = self.agent_bridge.provider.presets.get(idx).cloned() else { return };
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
}
