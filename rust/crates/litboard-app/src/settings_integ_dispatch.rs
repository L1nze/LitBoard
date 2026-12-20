//! 设置中心「集成与服务」及「偏好」动作分发器（BibTeX、MCP、AI、检索、嵌入与外观）。

use crate::app_settings::{AiProviderConfig, language_from_id, preset_from_theme_id};
use crate::cred_vault::{
    CRED_EMBED, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT, cred_translator_key, has_credential,
};
use crate::settings_ops::{export_bibtex_to_path_op, generate_mcp_config_json, research_stats_op};
use crate::settings_projection::project_settings_view;
use crate::state::{AppState, DispatchEffects};
use litboard_platform::ClipboardAction;
use litboard_ui::{SettingsAction, UiAppearance};
use std::path::PathBuf;

impl AppState {
    /// 处理「集成与服务」与「偏好」分组的意图动作，其余转发给云同步分发器。
    pub(crate) fn dispatch_integ_prefs_action(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        match action {
            SettingsAction::ExportBibNow => self.handle_export_bib_now(fx),
            SettingsAction::ClearBibPath => { self.view.settings.bib_export_path.clear(); self.save_settings_now(fx); }
            SettingsAction::CopyMcpConfig => self.handle_copy_mcp(fx),
            SettingsAction::TestTranslator => self.handle_test_translator(),
            SettingsAction::TestJournalRank => self.handle_test_rank(),
            SettingsAction::AddAiProvider => self.handle_add_ai_provider(fx),
            SettingsAction::RemoveAiProvider(i) => self.handle_remove_ai_provider(i, fx),
            SettingsAction::AddAiModel(i) => self.handle_add_ai_model(i, fx),
            SettingsAction::RemoveAiModel { provider_idx, model_idx } => self.handle_remove_ai_model(provider_idx, model_idx, fx),
            SettingsAction::SetActiveAiModel { provider_id, model } => self.handle_set_active_ai_model(provider_id, model, fx),
            SettingsAction::TestResearchSources => self.handle_test_research_sources(),
            SettingsAction::TestEmbedding => self.handle_test_embedding(),
            SettingsAction::BuildEmbeddingIndex => self.handle_build_embedding(),
            SettingsAction::SelectThemeId(id) => self.handle_select_theme_id(id, fx),
            SettingsAction::SelectLanguageId(id) => self.handle_select_language_id(id, fx),
            SettingsAction::SetFontScale(pct) => self.handle_set_font_scale(pct, fx),
            cloud => self.dispatch_cloud_settings_action(cloud, fx),
        }
    }

    /// 按配置路径立即导出全库 `.bib`。
    fn handle_export_bib_now(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let path = PathBuf::from(self.settings.bib_export_path.trim());
        match export_bibtex_to_path_op(self.workspace_ref(), &path) {
            Ok(msg) => { self.view.settings.bib_export_status = msg.clone(); fx.toast = Some(msg); }
            Err(err) => { self.view.settings.bib_export_status = format!("导出失败：{err}"); }
        }
    }

    /// 复制动态生成的 MCP 配置到系统剪贴板。
    fn handle_copy_mcp(&mut self, fx: &mut DispatchEffects) {
        let json = generate_mcp_config_json(&self.settings_rt.library_dir);
        self.view.settings.mcp_config_json = json.clone();
        self.view.settings.mcp_status = "已复制 MCP 配置 JSON".into();
        fx.clipboard = Some(ClipboardAction::CopyText(json));
        fx.toast = Some("MCP 配置已复制到剪贴板".into());
    }

    /// 校验划词翻译凭据与端点配置。
    fn handle_test_translator(&mut self) {
        let p = &self.view.settings.translator_provider;
        let free = matches!(p.as_str(), "volc" | "tencent" | "google" | "cnki" | "mymemory");
        let has_key = has_credential(self.credentials.as_ref(), &cred_translator_key(p));
        self.view.settings.translator_test_status = if free || has_key {
            format!("翻译服务 [{p}] 配置就绪（目标语言：{}）", self.view.settings.translator_target)
        } else {
            format!("翻译服务 [{p}] 需先填写 API Key")
        };
    }

    /// 校验期刊分区服务商凭据状态。
    fn handle_test_rank(&mut self) {
        let p = &self.view.settings.rank_provider;
        let key = if p == "easyscholar" { CRED_RANK_EASYSCHOLAR } else { CRED_RANK_SCIGREAT };
        self.view.settings.rank_test_status = if has_credential(self.credentials.as_ref(), key) {
            format!("期刊分区服务 [{p}] 凭据已就绪")
        } else {
            format!("请先填写 [{p}] 的 API Key")
        };
    }

    /// 添加一个新 AI 服务商（先同步已有草稿再追加，避免冲掉未落盘修改）。
    fn handle_add_ai_provider(&mut self, fx: &mut DispatchEffects) {
        let _ = crate::settings_projection::sync_view_to_settings(
            &mut self.settings,
            &mut self.view.settings,
            self.credentials.as_ref(),
        );
        let id = format!("provider_{}", self.next_seq());
        self.settings.providers.push(AiProviderConfig {
            id, name: format!("新服务商 {}", self.settings.providers.len() + 1),
            protocol: "openai_chat".into(), base_url: "https://api.openai.com/v1".into(),
            models: vec!["gpt-4.1-mini".into()],
        });
        self.view.settings = project_settings_view(&self.settings, self.credentials.as_ref(), &self.view.settings);
        self.view.settings.selected_provider_idx = self.view.settings.providers.len().saturating_sub(1);
        self.save_settings_now(fx);
    }

    /// 删除指定下标 AI 服务商。
    fn handle_remove_ai_provider(&mut self, idx: usize, fx: &mut DispatchEffects) {
        if self.view.settings.providers.len() > 1 && idx < self.view.settings.providers.len() {
            self.view.settings.providers.remove(idx);
            self.view.settings.selected_provider_idx = idx.saturating_sub(1);
            self.save_settings_now(fx);
        }
    }

    /// 为指定 AI 服务商追加模型名。
    fn handle_add_ai_model(&mut self, idx: usize, fx: &mut DispatchEffects) {
        if let Some(p) = self.view.settings.providers.get_mut(idx) {
            let name = p.new_model_draft.trim().to_owned();
            if !name.is_empty() && !p.models.contains(&name) {
                p.models.push(name);
                p.new_model_draft.clear();
                self.save_settings_now(fx);
            }
        }
    }

    /// 删除指定 AI 服务商的模型名。
    fn handle_remove_ai_model(&mut self, p_idx: usize, m_idx: usize, fx: &mut DispatchEffects) {
        if let Some(p) = self.view.settings.providers.get_mut(p_idx) && m_idx < p.models.len() {
            p.models.remove(m_idx);
            self.save_settings_now(fx);
        }
    }

    /// 切换全局默认 AI 服务商与模型。
    fn handle_set_active_ai_model(&mut self, pid: String, model: String, fx: &mut DispatchEffects) {
        self.view.settings.active_provider_id = pid;
        self.view.settings.active_model = model.clone();
        self.view.agent.model_name = model.clone();
        self.save_settings_now(fx);
        fx.toast = Some(format!("已切换默认模型：{model}"));
    }

    /// 检查科研检索服务凭据与邮箱配置状态。
    fn handle_test_research_sources(&mut self) {
        let email = if self.settings.openalex_email.is_empty() { "未填邮箱（匿名池）" } else { "已配 polite pool 邮箱" };
        let web = if self.settings.web_search_enabled { "网页检索已开启" } else { "网页检索关闭" };
        self.view.settings.sources_test_status = format!("OpenAlex/Crossref：{email} · {web}");
    }

    /// 校验向量嵌入端点与模型配置。
    fn handle_test_embedding(&mut self) {
        self.refresh_embed_source_hint();
        let has_key = has_credential(self.credentials.as_ref(), CRED_EMBED) || self.settings.embed_provider == "ollama";
        self.view.settings.embed_status = if !self.settings.embed_model.is_empty() && has_key {
            format!("向量模型 {} 端点就绪", self.settings.embed_model)
        } else {
            "请先填写向量模型名与对应 API Key（ollama 免 Key）".into()
        };
    }

    /// 触发调研库向量索引统计检查。
    fn handle_build_embedding(&mut self) {
        self.view.settings.embed_usage_hint = research_stats_op(&self.settings_rt.config_dir);
        self.view.settings.embed_status = "已完成调研库待嵌入队列扫描".into();
    }

    /// 刷新向量嵌入端点解析提示文案。
    pub(crate) fn refresh_embed_source_hint(&mut self) {
        let url = if !self.settings.embed_base_url.is_empty() {
            self.settings.embed_base_url.as_str()
        } else if self.settings.embed_provider == "ollama" {
            "http://127.0.0.1:11434/v1"
        } else {
            "沿用当前激活 AI 助手端点"
        };
        self.view.settings.embed_source_hint = url.to_owned();
    }

    /// 应用多套亮暗主题风格 ID 并落盘。
    fn handle_select_theme_id(&mut self, id: String, fx: &mut DispatchEffects) {
        self.view.settings.theme_id = id.clone();
        let preset = preset_from_theme_id(&id);
        self.view.theme_preset = preset;
        self.view.appearance = if id == "auto" {
            UiAppearance::System
        } else if preset.is_dark() {
            UiAppearance::Dark
        } else {
            UiAppearance::Light
        };
        self.settings.appearance = match self.view.appearance {
            UiAppearance::Dark => "dark".into(),
            UiAppearance::Light => "light".into(),
            UiAppearance::System => "system".into(),
        };
        fx.theme_preset = Some(preset);
        fx.appearance = Some(self.view.appearance);
        self.save_settings_now(fx);
    }

    /// 应用界面语言 ID 并落盘。
    fn handle_select_language_id(&mut self, id: String, fx: &mut DispatchEffects) {
        self.view.settings.language_id = id.clone();
        let lang = language_from_id(&id);
        self.view.language = lang;
        fx.language = Some(lang);
        self.save_settings_now(fx);
    }

    /// 调整界面字体缩放（85–130%）并落盘。
    fn handle_set_font_scale(&mut self, pct: u16, fx: &mut DispatchEffects) {
        let clamped = pct.clamp(85, 130);
        self.view.settings.font_scale_pct = clamped;
        fx.font_scale_pct = Some(clamped);
        self.save_settings_now(fx);
    }
}
