//! 设置中心「集成与服务」及「偏好」动作分发器（含真实后台网络探测与 10 套主题映射）。

use crate::actions_library::now_millis;
use crate::ai_provider_probe::{fetch_ai_models_real, test_ai_provider_real};
use crate::app_settings::{appearance_for_theme_id, canonical_theme_id, language_from_id, preset_from_theme_id};
use crate::cred_vault::{
    CRED_ELSEVIER, CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT,
    cred_ai_provider_key, cred_translator_key,
};
use crate::settings_bg::BgJobResult;
use crate::settings_ops::{
    register_library_to_research_op,
    research_stats_op,
};
use crate::settings_probes::{
    ServiceEndpoints, backfill_research_abstracts_real, probe_journal_rank_real,
    probe_research_sources_real, probe_translator_real,
};
use crate::state::{AppState, DispatchEffects};
use litboard_platform::ClipboardAction;
use litboard_ui::{AiProviderView, SettingsAction, UiAppearance};
use std::path::PathBuf;

impl AppState {
    /// 覆写外部学术与集成服务基址（供本地 `127.0.0.1` HTTP 集成测试使用）。
    pub fn set_service_endpoints(&mut self, endpoints: ServiceEndpoints) {
        self.settings_rt.endpoints = endpoints;
    }

    /// 分发集成和偏好设置动作。
    pub(crate) fn dispatch_integ_prefs_action(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        match action {
            SettingsAction::BackfillResearchAbstracts => self.handle_backfill_abstracts(fx),
            SettingsAction::RegisterLibraryResearch => self.handle_register_research(fx),
            SettingsAction::ExportBibNow => self.handle_export_bib_now(fx),
            SettingsAction::ClearBibPath => { self.view.settings.bib_export_path.clear(); self.save_settings_now(fx); }
            SettingsAction::CopyMcpConfig => self.handle_copy_mcp(fx),
            SettingsAction::TestTranslator => self.handle_test_translator(fx),
            SettingsAction::TestJournalRank => self.handle_test_rank(fx),
            SettingsAction::AddAiProvider => self.handle_add_ai_provider(fx),
            SettingsAction::RemoveAiProvider(i) => self.handle_remove_ai_provider(i, fx),
            SettingsAction::AddAiModel(i) => self.handle_add_ai_model(i, fx),
            SettingsAction::RemoveAiModel { provider_idx, model_idx } => self.handle_remove_ai_model(provider_idx, model_idx, fx),
            SettingsAction::SetActiveAiModel { provider_id, model } => self.handle_set_active_ai_model(provider_id, model, fx),
            SettingsAction::FetchAiModels(i) => self.handle_fetch_ai_models(i, fx),
            SettingsAction::TestAiProvider(i) => self.handle_test_ai_provider(i, fx),
            SettingsAction::TestResearchSources => self.handle_test_research_sources(fx),
            SettingsAction::SelectThemeId(id) => self.handle_select_theme_id(id, fx),
            SettingsAction::SelectLanguageId(id) => self.handle_select_language_id(id, fx),
            SettingsAction::SetFontScale(pct) => self.handle_set_font_scale(pct, fx),
            SettingsAction::SetReduceMotion(reduced) => self.set_reduce_motion(reduced, fx),
            cloud => self.dispatch_cloud_settings_action(cloud, fx),
        }
    }

    /// 按配置路径立即导出全库 `.bib`。
    fn handle_export_bib_now(&mut self, fx: &mut DispatchEffects) {
        if !self.save_settings_checked(fx) { return; }
        let path = PathBuf::from(self.settings.bib_export_path.trim());
        match self.export_bib_now(&path) {
            Ok(msg) => { self.view.settings.bib_export_status = msg.clone(); fx.toast = Some(msg); }
            Err(err) => { self.view.settings.bib_export_status = format!("导出失败：{err}"); }
        }
    }

    /// 复制动态生成的 MCP 配置到系统剪贴板。
    fn handle_copy_mcp(&mut self, fx: &mut DispatchEffects) {
        let json = self.current_mcp_config();
        self.view.settings.mcp_config_json = json.clone();
        self.view.settings.mcp_status = "已复制 MCP 配置 JSON".into();
        fx.clipboard = Some(ClipboardAction::CopyText(json));
        fx.toast = Some("MCP 配置已复制到剪贴板".into());
    }

    /// 后台真实调用 `TranslationService::test_connection` 探测划词翻译。
    fn handle_test_translator(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let prov = self.settings.translator_provider.clone();
        let target = self.settings.translator_target.clone();
        let model = self.settings.translator_model.clone();
        let key = self.credentials.get(&cred_translator_key(&prov)).ok().flatten().unwrap_or_default();
        let ep = self.settings_rt.endpoints.clone();
        self.view.settings.translator_test_status = format!("正在测试翻译服务 [{prov}]…");
        self.settings_rt.bg.spawn(move |cancel| {
            BgJobResult::TranslatorTest(probe_translator_real(&prov, &target, &model, &key, &ep, Some(cancel)))
        });
    }

    /// 后台真实用 `"Nature"` 调用 `JournalRankService::query` 探测期刊分区 API。
    fn handle_test_rank(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let prov = self.settings.rank_provider.clone();
        let cred_key = if prov == "easyscholar" { CRED_RANK_EASYSCHOLAR } else { CRED_RANK_SCIGREAT };
        let key = self.credentials.get(cred_key).ok().flatten().unwrap_or_default();
        let ep = self.settings_rt.endpoints.clone();
        let now = now_millis();
        self.view.settings.rank_test_status = format!("正在查询 Nature 分区 [{prov}]…");
        self.settings_rt.bg.spawn(move |cancel| {
            BgJobResult::JournalRankTest(probe_journal_rank_real(&prov, &key, now, &ep, Some(cancel)))
        });
    }

    /// 添加一个新 AI 服务商（先同步已有草稿再追加，避免冲掉未落盘修改）。
    fn handle_add_ai_provider(&mut self, fx: &mut DispatchEffects) {
        let id = loop {
            let candidate = format!("provider_{}", self.next_seq());
            if !self.view.settings.providers.iter().any(|p| p.id == candidate) { break candidate; }
        };
        let providers = &mut self.view.settings.providers;
        providers.push(AiProviderView {
            id, name: format!("新服务商 {}", providers.len() + 1),
            protocol: "openai_chat".into(), base_url: "https://api.openai.com/v1".into(),
            models: vec!["gpt-4.1-mini".into()], has_api_key: false,
            api_key_draft: String::new(), new_model_draft: String::new(),
        });
        self.view.settings.selected_provider_idx = providers.len().saturating_sub(1);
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
        self.view.settings.active_model = model;
        if self.save_settings_checked(fx) {
            fx.toast = Some(format!("已切换默认模型：{}", self.settings.active_model));
        }
    }

    /// 后台真实请求当前服务商 `/models` 接口拉取可用模型列表。
    fn handle_fetch_ai_models(&mut self, idx: usize, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let Some(p) = self.settings.providers.get(idx).cloned() else { return };
        let key = self.credentials.get(&cred_ai_provider_key(&p.id)).ok().flatten().unwrap_or_default();
        self.view.settings.ai_test_status = format!("正在从 {} 拉取模型列表…", p.name);
        self.settings_rt.bg.spawn(move |cancel| BgJobResult::AiModelsFetched {
            provider_idx: idx,
            result: fetch_ai_models_real(&p.base_url, &p.protocol, &key, Some(cancel)),
        });
    }

    /// 后台真实向当前服务商选定模型发送极简探测请求。
    fn handle_test_ai_provider(&mut self, idx: usize, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let Some(p) = self.settings.providers.get(idx).cloned() else { return };
        let model = if self.settings.active_provider_id == p.id && !self.settings.active_model.trim().is_empty() {
            self.settings.active_model.clone()
        } else {
            p.models.first().cloned().unwrap_or_default()
        };
        let key = self.credentials.get(&cred_ai_provider_key(&p.id)).ok().flatten().unwrap_or_default();
        self.view.settings.ai_test_status = format!("正在测试模型 [{model}]…");
        self.settings_rt.bg.spawn(move |cancel| {
            BgJobResult::AiProviderTested(test_ai_provider_real(&p.base_url, &p.protocol, &model, &key, Some(cancel)))
        });
    }

    /// 后台真实探测 OpenAlex 与 Crossref polite pool 可达性。
    fn handle_test_research_sources(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let email = self.settings.openalex_email.clone();
        let oa_key = self.credentials.get(CRED_OPENALEX).ok().flatten().unwrap_or_default();
        let ep = self.settings_rt.endpoints.clone();
        self.view.settings.sources_test_status = "正在探测 OpenAlex / Crossref 服务…".into();
        self.settings_rt.bg.spawn(move |cancel| {
            BgJobResult::ResearchSourcesTest(probe_research_sources_real(&email, &oa_key, &ep, Some(cancel)))
        });
    }

    /// 应用固定主题或跟随系统并落盘。
    fn handle_select_theme_id(&mut self, id: String, fx: &mut DispatchEffects) {
        let id = canonical_theme_id(&id);
        self.view.settings.theme_id = id.into();
        let preset = preset_from_theme_id(id);
        self.view.theme_preset = preset;
        self.view.appearance = appearance_for_theme_id(id);
        fx.theme_preset = (self.view.appearance != UiAppearance::System).then_some(preset);
        fx.appearance = Some(self.view.appearance);
        self.save_settings_now(fx);
    }

    /// 保存动效偏好后刷新各窗口的主题。
    fn set_reduce_motion(&mut self, reduced: bool, fx: &mut DispatchEffects) {
        self.view.settings.reduce_motion = reduced;
        if self.save_settings_checked(fx) {
            let appearance = self.startup_effects();
            fx.appearance = appearance.appearance;
            fx.theme_preset = appearance.theme_preset;
        } else {
            self.view.settings.reduce_motion = self.settings.reduce_motion;
        }
    }

    /// 应用界面语言 ID 并落盘。
    fn handle_select_language_id(&mut self, id: String, fx: &mut DispatchEffects) {
        self.view.settings.language_id = id.clone();
        let lang = language_from_id(&id);
        self.view.language = lang;
        fx.language = Some(lang);
        self.save_settings_now(fx);
    }

    /// 调整界面字体缩放（85–150%）并落盘。
    fn handle_set_font_scale(&mut self, pct: u16, fx: &mut DispatchEffects) {
        let clamped = litboard_ui::settings_state::font_scale(pct);
        self.view.settings.font_scale_pct = clamped;
        fx.font_scale_pct = Some(clamped);
        self.save_settings_now(fx);
    }

    /// 将文献库活跃文献注册关联到调研库。
    fn handle_register_research(&mut self, fx: &mut DispatchEffects) {
        if self.has_unsaved_library_changes() {
            self.view.settings.research_status = "请先保存文献库修改".into();
            return;
        }
        match register_library_to_research_op(self.research_db.as_deref(), self.workspace_ref()) {
            Ok(msg) => {
                self.view.settings.research_stats_text = research_stats_op(self.research_db.as_deref());
                self.view.settings.research_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => { self.view.settings.research_status = format!("关联失败：{err}"); }
        }
    }

    /// 后台真实扫描 `ResearchDb` 缺摘要文献并经 Crossref/OpenAlex/Elsevier 回填写库。
    fn handle_backfill_abstracts(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        if self.research_db.is_none() {
            self.view.settings.research_status = "调研库不可用".into();
            return;
        }
        let dir = self.settings_rt.library_dir.clone();
        let email = self.settings.openalex_email.clone();
        let els_key = self.credentials.get(CRED_ELSEVIER).ok().flatten().unwrap_or_default();
        let ep = self.settings_rt.endpoints.clone();
        self.view.settings.research_status = "正在后台扫描调研库并回填摘要…".into();
        self.settings_rt.bg.spawn(move |cancel| {
            BgJobResult::AbstractBackfillDone(backfill_research_abstracts_real(&dir, &email, &els_key, &ep, Some(cancel)))
        });
    }
}
