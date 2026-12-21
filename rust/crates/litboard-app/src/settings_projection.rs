//! `AppSettings` 与 `SettingsViewState` 双向同步及敏感凭据草稿安全冲刷。

use crate::app_settings::{AiProviderConfig, AppSettings};
use crate::cred_vault::{
    CRED_ELSEVIER, CRED_EMBED, CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT, CRED_S2,
    CRED_TINYFISH, CRED_WANFANG, CRED_WEBDAV_PASS, cred_ai_provider_key, cred_translator_key,
    has_credential,
};
use litboard_platform::CredentialStore;
use litboard_ui::{AiProviderView, SettingsViewState};

/// 将持久化设置与凭据保存状态投影到 `SettingsViewState`。
pub fn project_settings_view(
    cfg: &AppSettings,
    creds: &dyn CredentialStore,
    prev: &SettingsViewState,
) -> SettingsViewState {
    let mut v = prev.clone();
    project_storage_cloud(cfg, &mut v);
    project_integrations_prefs(cfg, creds, &mut v);
    refresh_cred_flags(&mut v, creds);
    v
}

/// 投影「数据与备份」与「云同步」字段。
fn project_storage_cloud(cfg: &AppSettings, v: &mut SettingsViewState) {
    v.config_dir = cfg.config_dir.clone();
    v.library_dir = cfg.library_dir.clone();
    v.agent_session_root = cfg.agent_session_root.clone();
    v.zotero_dir = cfg.zotero_dir.clone();
    v.zotero_webdav_folder = cfg.zotero_webdav_folder.clone();
    v.backup_dir = cfg.backup_dir.clone();
    v.backup_keep_limit = cfg.backup_keep_limit.to_string();
    v.webdav_url = cfg.webdav_url.clone();
    v.webdav_user = cfg.webdav_user.clone();
    v.webdav_folder = cfg.webdav_folder.clone();
    v.webdav_pacing = cfg.webdav_pacing.clone();
    v.auto_sync = cfg.auto_sync;
}

/// 投影「集成与服务」与「偏好」字段。
fn project_integrations_prefs(
    cfg: &AppSettings,
    creds: &dyn CredentialStore,
    v: &mut SettingsViewState,
) {
    v.bib_export_path = cfg.bib_export_path.clone();
    v.pdf_rename_template = cfg.pdf_rename_template.clone();
    v.auto_rename_on_import = cfg.auto_rename_on_import;
    v.translator_provider = cfg.translator_provider.clone();
    v.translator_target = cfg.translator_target.clone();
    v.translator_model = cfg.translator_model.clone();
    v.translator_auto = cfg.auto_translate;
    v.rank_provider = cfg.rank_provider.clone();
    v.active_provider_id = cfg.active_provider_id.clone();
    v.active_model = cfg.active_model.clone();
    v.permission_mode = cfg.permission_mode.clone();
    v.auto_compact = cfg.auto_compact;
    v.show_suggestions = cfg.show_suggestions;
    v.allow_steering = cfg.allow_steering;
    v.context_tokens = cfg.context_tokens.to_string();
    v.max_output_tokens = cfg.max_output_tokens.to_string();
    v.openalex_email = cfg.openalex_email.clone();
    v.web_search_enabled = cfg.web_search_enabled;
    v.embed_provider = cfg.embed_provider.clone();
    v.embed_base_url = cfg.embed_base_url.clone();
    v.embed_model = cfg.embed_model.clone();
    v.theme_id = cfg.theme_preset.clone();
    v.language_id = cfg.language.clone();
    v.font_scale_pct = cfg.font_scale_pct;
    v.shortcut_pdf_only = cfg.shortcut_pdf_only.clone();
    v.shortcut_bibkey = cfg.shortcut_bibkey.clone();
    v.providers = cfg.providers.iter().map(|p| AiProviderView {
        id: p.id.clone(), name: p.name.clone(), protocol: p.protocol.clone(),
        base_url: p.base_url.clone(), models: p.models.clone(),
        has_api_key: has_credential(creds, &cred_ai_provider_key(&p.id)),
        api_key_draft: String::new(), new_model_draft: String::new(),
    }).collect();
}

/// 刷新视图中所有敏感凭据的「已加密保存」布尔标志。
pub fn refresh_cred_flags(v: &mut SettingsViewState, creds: &dyn CredentialStore) {
    v.has_webdav_password = has_credential(creds, CRED_WEBDAV_PASS);
    v.has_translator_key = has_credential(creds, &cred_translator_key(&v.translator_provider));
    v.has_scigreat_key = has_credential(creds, CRED_RANK_SCIGREAT);
    v.has_easyscholar_key = has_credential(creds, CRED_RANK_EASYSCHOLAR);
    v.has_openalex_key = has_credential(creds, CRED_OPENALEX);
    v.has_wanfang_key = has_credential(creds, CRED_WANFANG);
    v.has_s2_key = has_credential(creds, CRED_S2);
    v.has_elsevier_key = has_credential(creds, CRED_ELSEVIER);
    v.has_tinyfish_key = has_credential(creds, CRED_TINYFISH);
    v.has_embed_key = has_credential(creds, CRED_EMBED);
    for p in &mut v.providers {
        p.has_api_key = has_credential(creds, &cred_ai_provider_key(&p.id));
    }
}

/// 将用户界面编辑后的字段同步回 `AppSettings`，并把非空密钥草稿写入 `CredentialStore`。
pub fn sync_view_to_settings(
    cfg: &mut AppSettings,
    v: &mut SettingsViewState,
    creds: &dyn CredentialStore,
) -> Result<(), String> {
    sync_storage_cloud(cfg, v);
    sync_integrations_prefs(cfg, v);
    flush_secret_drafts(v, creds)
}

/// 写回「数据与备份」与「云同步」字段。
fn sync_storage_cloud(cfg: &mut AppSettings, v: &SettingsViewState) {
    cfg.config_dir = v.config_dir.trim().to_owned();
    cfg.library_dir = v.library_dir.trim().to_owned();
    cfg.agent_session_root = v.agent_session_root.trim().to_owned();
    cfg.zotero_dir = v.zotero_dir.trim().to_owned();
    cfg.zotero_webdav_folder = v.zotero_webdav_folder.trim().to_owned();
    cfg.backup_dir = v.backup_dir.trim().to_owned();
    cfg.backup_keep_limit = v.backup_keep_limit.trim().parse::<usize>().unwrap_or(7).clamp(1, 100);
    cfg.webdav_url = v.webdav_url.trim().to_owned();
    cfg.webdav_user = v.webdav_user.trim().to_owned();
    cfg.webdav_folder = v.webdav_folder.trim().to_owned();
    cfg.webdav_pacing = v.webdav_pacing.clone();
    cfg.auto_sync = v.auto_sync;
}

/// 写回「集成与服务」与「偏好」字段。
fn sync_integrations_prefs(cfg: &mut AppSettings, v: &SettingsViewState) {
    cfg.bib_export_path = v.bib_export_path.trim().to_owned();
    cfg.pdf_rename_template = v.pdf_rename_template.trim().to_owned();
    cfg.auto_rename_on_import = v.auto_rename_on_import;
    cfg.translator_provider = v.translator_provider.clone();
    cfg.translator_target = v.translator_target.clone();
    cfg.translator_model = v.translator_model.trim().to_owned();
    cfg.auto_translate = v.translator_auto;
    cfg.rank_provider = v.rank_provider.clone();
    cfg.active_provider_id = v.active_provider_id.clone();
    cfg.active_model = v.active_model.clone();
    cfg.permission_mode = v.permission_mode.clone();
    cfg.auto_compact = v.auto_compact;
    cfg.show_suggestions = v.show_suggestions;
    cfg.allow_steering = v.allow_steering;
    cfg.context_tokens = v.context_tokens.trim().parse().unwrap_or(256_000);
    cfg.max_output_tokens = v.max_output_tokens.trim().parse().unwrap_or(12_800);
    cfg.openalex_email = v.openalex_email.trim().to_owned();
    cfg.web_search_enabled = v.web_search_enabled;
    cfg.embed_provider = v.embed_provider.clone();
    cfg.embed_base_url = v.embed_base_url.trim().to_owned();
    cfg.embed_model = v.embed_model.trim().to_owned();
    cfg.theme_preset = v.theme_id.clone();
    cfg.language = v.language_id.clone();
    cfg.font_scale_pct = v.font_scale_pct.clamp(85, 130);
    if !v.shortcut_pdf_only.trim().is_empty() { cfg.shortcut_pdf_only = v.shortcut_pdf_only.trim().to_owned(); }
    if !v.shortcut_bibkey.trim().is_empty() { cfg.shortcut_bibkey = v.shortcut_bibkey.trim().to_owned(); }
    cfg.providers = v.providers.iter().map(|p| AiProviderConfig {
        id: p.id.clone(), name: p.name.clone(), protocol: p.protocol.clone(),
        base_url: p.base_url.clone(), models: p.models.clone(),
    }).collect();
}

/// 将非空凭据草稿写入独立 `CredentialStore` 并清空明文草稿缓冲。
fn flush_secret_drafts(v: &mut SettingsViewState, creds: &dyn CredentialStore) -> Result<(), String> {
    let rank_key = if v.rank_provider == "easyscholar" { CRED_RANK_EASYSCHOLAR } else { CRED_RANK_SCIGREAT };
    let tr_key = cred_translator_key(&v.translator_provider);
    let pairs: [(&str, &mut String); 9] = [
        (CRED_WEBDAV_PASS, &mut v.webdav_password_draft),
        (&tr_key, &mut v.translator_key_draft),
        (rank_key, &mut v.rank_key_draft),
        (CRED_OPENALEX, &mut v.openalex_key_draft),
        (CRED_WANFANG, &mut v.wanfang_key_draft),
        (CRED_S2, &mut v.s2_key_draft),
        (CRED_ELSEVIER, &mut v.elsevier_key_draft),
        (CRED_TINYFISH, &mut v.tinyfish_key_draft),
        (CRED_EMBED, &mut v.embed_key_draft),
    ];
    for (key, draft) in pairs {
        if !draft.trim().is_empty() {
            creds.set(key, draft.trim()).map_err(|e| e.to_string())?;
            draft.clear();
        }
    }
    for p in &mut v.providers {
        if !p.api_key_draft.trim().is_empty() {
            creds.set(&cred_ai_provider_key(&p.id), p.api_key_draft.trim()).map_err(|e| e.to_string())?;
            p.api_key_draft.clear();
        }
    }
    refresh_cred_flags(v, creds);
    Ok(())
}
