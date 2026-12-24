//! 阅读器译文请求与共享自动翻译偏好。

use crate::reader_services::{TranslateRequest, translator_provider_label, vlm::translate_selection};
use crate::state::{AppState, DispatchEffects};
use litboard_ui::reader_types::{ReaderTranslationRequest as Request, ReaderTranslationSource as Source};

impl AppState {
    /// 同步阅读器自动翻译选项并保存配置。
    pub(super) fn reader_toggle_auto_translate(&mut self, enabled: bool, fx: &mut DispatchEffects) {
        self.settings.auto_translate = enabled;
        self.view.settings.translator_auto = enabled;
        for tab in &mut self.view.reader_tabs { tab.auto_translate = enabled; }
        if self.library.is_some()
            && let Err(err) = crate::app_settings::save_settings_atomic(&self.settings_rt.config_dir, &self.settings) {
            self.view.settings.save_status = err.clone();
            fx.toast = Some(format!("保存自动翻译设置失败：{err}"));
        }
    }

    /// 兼容直接调用划词翻译的旧动作。
    pub(super) fn reader_translate_selection(&mut self, id: &str, text: &str, lang: &str, key: &str, fx: &mut DispatchEffects) {
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) else { return };
        if text.trim().is_empty() { return; }
        let source = if tab.popover.open && tab.excerpt_text == text { Source::Popover } else { Source::Excerpt };
        if source == Source::Excerpt { tab.excerpt_text = text.to_owned(); }
        self.reader_translate_from(id, source, lang, key, fx);
    }

    /// 冻结来源及身份，所有回执沿用同一检查。
    pub(super) fn reader_translate_from(&mut self, id: &str, source: Source, lang: &str, key: &str, fx: &mut DispatchEffects) {
        let Some(text) = self.view.reader_tabs.iter().find(|t| t.id == id).and_then(|t| source.text(t)).map(str::to_owned) else { return };
        if text.trim().is_empty() { return; }
        self.sync_reader_translation_config();
        let request = Request { id: self.next_seq(), source, text, language: lang.to_owned(),
            provider: self.settings.translator_provider.clone(), configured_target: self.settings.translator_target.clone() };
        let label = translator_provider_label(&request.provider);
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) {
            tab.invalidate_translation();
            tab.translate_target_lang = lang.to_owned();
            tab.translator_provider_label = label.clone();
            tab.translate_status = "正在翻译…".into();
            tab.translation_request = Some(request.clone());
            tab.translation_pending = true;
        }
        let live = self.settings_rt.bg.waker.as_ref().and_then(|s| s.lock().ok()?.as_ref().map(|_| ())).is_some();
        let background = if self.translate_client.is_default_ureq() { live } else { self.translate_client.runs_in_background() };
        if background {
            self.spawn_reader_translation(id, request, key, label);
        } else {
            let mut label = label;
            let result = run_translation(&*self.translate_client, &self.settings, self.credentials.as_ref(), &request, key, &mut label);
            self.finish_reader_translation(id, request, &label, result, fx);
        }
    }

    /// 桌面翻译统一后台执行，测试客户端也走相同回执路径。
    fn spawn_reader_translation(&mut self, id: &str, request: Request, key: &str, mut label: String) {
        let (cfg, cfg_dir) = (self.settings.clone(), self.settings_rt.config_dir.clone());
        let (tab_id, key, client) = (id.to_owned(), key.to_owned(), self.translate_client.clone());
        self.settings_rt.bg.spawn(move |_| {
            let creds = crate::cred_vault::ProtectedFileCredentialStore::open(&cfg_dir);
            let result = run_translation(&*client, &cfg, &creds, &request, &key, &mut label);
            crate::settings_bg::BgJobResult::ReaderTranslateDone { tab_id, provider_label: label, result, request }
        });
    }

    /// 作废过期译文并投影现行偏好。
    pub(crate) fn invalidate_reader_translations(&mut self) {
        for tab in &mut self.view.reader_tabs {
            if tab.translation_request.as_ref().is_some_and(|r| {
                (tab.translation_pending && self.view.active_tab_id.as_deref() != Some(&tab.id))
                    || r.provider != self.settings.translator_provider || r.configured_target != self.settings.translator_target
                    || !r.matches(tab)
            }) { tab.invalidate_translation(); }
        }
        self.sync_reader_translation_config();
    }

    /// 为现有及刚打开的PDF应用翻译设置。
    pub(super) fn sync_reader_translation_config(&mut self) {
        let provider = &self.settings.translator_provider;
        let target = &self.settings.translator_target;
        let changed = self.reader_translation_config.as_ref().is_none_or(|(p, t)| p != provider || t != target);
        if changed { self.reader_translation_config = Some((provider.clone(), target.clone())); }
        let lang = if target.starts_with("en") { "en" } else { "zh-CN" };
        for tab in self.view.reader_tabs.iter_mut().filter(|t| t.kind == "PDF") {
            if changed || tab.translator_provider_label.is_empty() {
                if changed { tab.invalidate_translation(); }
                tab.translate_target_lang = lang.into();
                tab.translator_provider_label = translator_provider_label(provider);
            }
            tab.auto_translate = self.settings.auto_translate;
        }
    }

    /// 忽略已被替换、取消、关闭或切换来源的响应（包括错误）。
    pub(crate) fn finish_reader_translation(&mut self, id: &str, request: Request, label: &str, result: Result<(String, String), String>, fx: &mut DispatchEffects) {
        self.invalidate_reader_translations();
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id && t.translation_pending && t.translation_request.as_ref() == Some(&request)) else { return };
        tab.translation_pending = false;
        tab.translator_provider_label = label.to_owned();
        match result {
            Ok((tr, status)) => {
                (tab.translate_result, tab.translate_status) = (tr, status);
                fx.toast = Some("划词翻译完成".into());
            }
            Err(err) => { tab.translate_status = err.clone(); self.push_issue("warn", err); }
        }
    }
}

/// 通过配置选定的翻译服务或注入客户端执行翻译。
fn run_translation(client: &dyn crate::reader_services::TranslateClient, cfg: &crate::app_settings::AppSettings,
    creds: &dyn litboard_platform::CredentialStore, request: &Request, key: &str, label: &mut String) -> Result<(String, String), String> {
    if client.is_default_ureq() {
        translate_selection(cfg, creds, &request.text, &request.language, key, label)
    } else {
        client.translate(&TranslateRequest { text: request.text.clone(), target_lang: request.language.clone(), api_key: key.to_owned() })
            .map(|t| (t, "翻译完成".into()))
    }
}
