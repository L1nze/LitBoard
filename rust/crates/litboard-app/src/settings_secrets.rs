//! 输入只传草稿，保存后展示脱敏片段。仅在用户点击复制时从凭据库读取完整值。

use crate::cred_vault::{
    CRED_ELSEVIER, CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT,
    CRED_S2, CRED_WANFANG, CRED_WEBDAV_PASS, cred_ai_provider_key, cred_translator_key,
};
use crate::state::{AppState, DispatchEffects};
use litboard_platform::{ClipboardAction, CredentialStore};
use litboard_ui::{SettingsViewState, settings_actions::SecretField};

/// 明确映射允许用户复制的服务商，不接受任意存储键名。
fn key(field: &SecretField) -> String {
    match field {
        SecretField::Ai(id) => cred_ai_provider_key(id),
        SecretField::Translator(id) => cred_translator_key(id),
        SecretField::WebDav => CRED_WEBDAV_PASS.into(),
        SecretField::SciGreat => CRED_RANK_SCIGREAT.into(),
        SecretField::EasyScholar => CRED_RANK_EASYSCHOLAR.into(),
        SecretField::OpenAlex => CRED_OPENALEX.into(),
        SecretField::Wanfang => CRED_WANFANG.into(),
        SecretField::SemanticScholar => CRED_S2.into(),
        SecretField::Elsevier => CRED_ELSEVIER.into(),
    }
}

/// 统一显示首尾各两位，短值自动减少可见字符。
pub(crate) fn mask(raw: &str) -> String {
    let raw = raw.trim();
    let len = raw.chars().count();
    let width = match len { 0 => return String::new(), 1..=4 => 0, 5..=7 => 1, _ => 2 };
    let visible = |c: &char| !c.is_control() && !c.is_whitespace();
    let first: String = raw.chars().take(width).filter(visible).collect();
    let last: String = raw.chars().skip(len-width).filter(visible).collect();
    format!("·{first}·······{last}")
}

/// 仅投影脱敏文案，并据此更新已有配置标记。
pub(crate) fn refresh(v: &mut SettingsViewState, store: &dyn CredentialStore) {
    use SecretField::*;
    let translator = Translator(v.translator_provider.clone());
    let fields = [WebDav, SciGreat, EasyScholar, OpenAlex, Wanfang, SemanticScholar, Elsevier, translator.clone()];
    let ai = v.providers.iter().map(|p| Ai(p.id.clone()));
    v.secret_hints = fields.into_iter().chain(ai).filter_map(|field| {
        let value = store.get(&key(&field)).ok().flatten()?;
        let hint = mask(&value);
        (!hint.is_empty()).then_some((field, hint))
    }).collect();
    let saved = |field: &SecretField| v.secret_hints.contains_key(field);
    v.has_webdav_password = saved(&WebDav);
    v.has_translator_key = saved(&translator);
    v.has_scigreat_key = saved(&SciGreat);
    v.has_easyscholar_key = saved(&EasyScholar);
    v.has_openalex_key = saved(&OpenAlex);
    v.has_wanfang_key = saved(&Wanfang);
    v.has_s2_key = saved(&SemanticScholar);
    v.has_elsevier_key = saved(&Elsevier);
    for provider in &mut v.providers { provider.has_api_key = saved(&Ai(provider.id.clone())); }
}

/// 仅写剪贴板副作用，密钥不能进入命令日志。
pub(crate) fn copy_value(value: String, fx: &mut DispatchEffects) {
    fx.clipboard = Some(ClipboardAction::CopyText(value));
    fx.toast = Some("已复制到剪贴板".into());
}

impl AppState {
    /// 复制当前视图中已配置的那一项。
    pub(super) fn copy_secret(&mut self, field: SecretField, fx: &mut DispatchEffects) {
        if !self.view.settings.secret_hints.contains_key(&field) {
            fx.toast = Some("尚未保存该凭据".into());
            return;
        }
        match self.credentials.get(&key(&field)) {
            Ok(Some(value)) if !value.is_empty() => copy_value(value, fx),
            _ => fx.toast = Some("凭据读取失败，请重新打开设置".into()),
        }
    }

    /// 切换时先保存旧草稿，防止写入另一服务商。
    pub(super) fn select_secret_provider(&mut self, provider: String, rank: bool, fx: &mut DispatchEffects) {
        let v = &self.view.settings;
        let draft = if rank { &v.rank_key_draft } else { &v.translator_key_draft };
        if !draft.is_empty() && !self.save_settings_checked(fx) { return; }
        let view = &mut self.view.settings;
        if rank {
            view.rank_provider = provider;
            view.rank_test_status.clear();
        } else {
            view.translator_provider = provider;
            view.translator_test_status.clear();
        }
        self.save_settings_now(fx);
    }
}
