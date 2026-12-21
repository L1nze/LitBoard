//! 设置中心「集成与服务」及「偏好」动作分发器（含真实后台网络探测与 10 套主题映射）。

use crate::actions_library::now_millis;
use crate::ai_provider_probe::{fetch_ai_models_real, test_ai_provider_real};
use crate::app_settings::{AiProviderConfig, language_from_id, preset_from_theme_id};
use crate::cred_vault::{
    CRED_ELSEVIER, CRED_EMBED, CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT,
    cred_ai_provider_key, cred_translator_key, has_credential,
};
use crate::settings_bg::BgJobResult;
use crate::settings_ops::{
    export_bibtex_to_path_op, generate_mcp_config_json, register_library_to_research_op,
    research_stats_op,
};
use crate::settings_probes::{
    ServiceEndpoints, backfill_research_abstracts_real, probe_journal_rank_real,
    probe_research_sources_real, probe_translator_real,
};
use crate::settings_projection::{project_settings_view, sync_view_to_settings};
use crate::state::{AppState, DispatchEffects};
use litboard_platform::ClipboardAction;
use litboard_research::{EMBED_RECIPE, ResearchDb};
use litboard_ui::{SettingsAction, UiAppearance};
use std::path::PathBuf;

impl AppState {
    /// 覆写外部学术与集成服务基址（供本地 `127.0.0.1` HTTP 集成测试使用）。
    pub fn set_service_endpoints(&mut self, endpoints: ServiceEndpoints) {
        self.settings_rt.endpoints = endpoints;
    }

    /// 处理「集成与服务」与「偏好」分组的意图动作，其余转发给云同步分发器。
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
            SettingsAction::TestEmbedding => self.handle_test_embedding(fx),
            SettingsAction::BuildEmbeddingIndex => self.handle_build_embedding(fx),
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
        let _ = sync_view_to_settings(&mut self.settings, &mut self.view.settings, self.credentials.as_ref());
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

    /// 如实检查可选向量嵌入配置（未配置时明确说明，不伪报就绪）。
    fn handle_test_embedding(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        self.refresh_embed_source_hint();
        let has_key = has_credential(self.credentials.as_ref(), CRED_EMBED) || self.settings.embed_provider == "ollama";
        if self.settings.embed_model.trim().is_empty() || !has_key {
            self.view.settings.embed_status = "向量嵌入为可选功能（当前未配置模型与密钥，不影响正常使用）".into();
            return;
        }
        self.view.settings.embed_status = format!("可选向量模型 [{}] 配置完整（端点：{}）", self.settings.embed_model, self.view.settings.embed_source_hint);
    }

    /// 如实报告调研库可选向量覆盖情况（未配置时不伪报扫描完成）。
    fn handle_build_embedding(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        if self.settings.embed_model.trim().is_empty() {
            self.view.settings.embed_status = "未配置向量模型：当前按无向量嵌入模式运行（FTS 全文检索可用）".into();
            return;
        }
        let dir = self.settings_rt.config_dir.join("research");
        match ResearchDb::open(&dir).and_then(|db| db.pending_embeddings(&self.settings.embed_model, EMBED_RECIPE, 100)) {
            Ok(pending) => {
                self.view.settings.embed_usage_hint = format!("待嵌入队列：{} 篇（模型 {}）", pending.len(), self.settings.embed_model);
                self.view.settings.embed_status = "向量索引需外部嵌入端点在线执行，当前已统计待处理数量".into();
            }
            Err(e) => { self.view.settings.embed_status = format!("读取调研库失败：{e}"); }
        }
    }

    /// 刷新向量嵌入端点解析提示文案。
    pub(crate) fn refresh_embed_source_hint(&mut self) {
        let url = if !self.settings.embed_base_url.is_empty() {
            self.settings.embed_base_url.as_str()
        } else if self.settings.embed_provider == "ollama" {
            "http://127.0.0.1:11434/v1"
        } else {
            "未配置（可选，默认不启用向量嵌入）"
        };
        self.view.settings.embed_source_hint = url.to_owned();
    }

    /// 应用 10 套 Electron 亮/暗主题风格 ID 并落盘。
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

    /// 将文献库活跃文献注册关联到调研库。
    fn handle_register_research(&mut self, fx: &mut DispatchEffects) {
        let ws = self.workspace_ref().clone();
        match register_library_to_research_op(&self.settings_rt.config_dir, &ws) {
            Ok(msg) => {
                self.view.settings.research_stats_text = research_stats_op(&self.settings_rt.config_dir);
                self.view.settings.research_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => { self.view.settings.research_status = format!("关联失败：{err}"); }
        }
    }

    /// 后台真实扫描 `ResearchDb` 缺摘要文献并经 Crossref/OpenAlex/Elsevier 回填写库。
    fn handle_backfill_abstracts(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let cfg_dir = self.settings_rt.config_dir.clone();
        let email = self.settings.openalex_email.clone();
        let els_key = self.credentials.get(CRED_ELSEVIER).ok().flatten().unwrap_or_default();
        let ep = self.settings_rt.endpoints.clone();
        self.view.settings.research_status = "正在后台扫描调研库并回填摘要…".into();
        self.settings_rt.bg.spawn(move |cancel| {
            BgJobResult::AbstractBackfillDone(backfill_research_abstracts_real(&cfg_dir, &email, &els_key, &ep, Some(cancel)))
        });
    }
}
