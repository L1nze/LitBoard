//! `AppSettings` 与 `SettingsViewState` 双向同步及敏感凭据草稿安全冲刷。

use crate::app_settings::{AiProviderConfig, AppSettings, canonical_theme_id, save_settings_atomic};
use crate::settings_webdav::{CredentialChanges, advance_version, extract_portable_config, normalize_active_model, remove_changed_provider_keys};
use crate::settings_webdav::normalize_webdav_folder;
use std::path::Path;
use crate::cred_vault::{
    CRED_ELSEVIER, CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT, CRED_S2,
    CRED_WANFANG, CRED_WEBDAV_PASS, cred_ai_provider_key, cred_translator_key,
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

/// 投影「数据管理」与「云同步」字段。
fn project_storage_cloud(cfg: &AppSettings, v: &mut SettingsViewState) {
    v.config_dir = cfg.config_dir.clone();
    v.library_dir = cfg.library_dir.clone();
    v.agent_session_root = cfg.agent_session_root.clone();
    v.zotero_dir = cfg.zotero_dir.clone();
    v.zotero_webdav_folder = cfg.zotero_webdav_folder.clone();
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
    project_preferences(cfg, v);
    project_ai_providers(cfg, creds, v);
}

/// 映射界面和检索偏好。
fn project_preferences(cfg: &AppSettings, v: &mut SettingsViewState) {
    v.openalex_email = cfg.openalex_email.clone();
    v.theme_id = canonical_theme_id(&cfg.theme_preset).into();
    v.language_id = cfg.language.clone();
    v.font_scale_pct = litboard_ui::settings_state::font_scale(cfg.font_scale_pct);
    v.reduce_motion = cfg.reduce_motion;
    v.new_library_tab_location = cfg.new_library_tab_location;
    v.tab_title_format = cfg.tab_title_format;
    v.open_reader_in_window = cfg.open_reader_in_window;
    v.open_note_in_window = cfg.open_note_in_window;
    v.shortcut_pdf_only = cfg.shortcut_pdf_only.clone();
    v.shortcut_bibkey = cfg.shortcut_bibkey.clone();
}

/// 映射模型与凭据状态。
fn project_ai_providers(cfg: &AppSettings, creds: &dyn CredentialStore, v: &mut SettingsViewState) {
    v.providers = cfg.providers.iter().map(|p| AiProviderView {
        id: p.id.clone(), name: p.name.clone(), protocol: p.protocol.clone(),
        base_url: p.base_url.clone(), models: p.models.clone(),
        has_api_key: has_credential(creds, &cred_ai_provider_key(&p.id)),
        api_key_draft: String::new(), new_model_draft: String::new(),
    }).collect();
}

/// 仅把脱敏的凭据状态传入设置视图。
pub fn refresh_cred_flags(v: &mut SettingsViewState, creds: &dyn CredentialStore) {
    crate::settings_dispatch::secrets::refresh(v,creds);
}

/// 校验设置并暂存密钥草稿。
pub fn sync_view_to_settings(
    cfg: &mut AppSettings,
    v: &mut SettingsViewState,
    creds: &dyn CredentialStore,
) -> Result<(), String> {
    let folder = normalize_webdav_folder(&v.webdav_folder)?;
    let shortcuts = litboard_ui::shortcuts_handler::validate_shortcuts(&v.shortcut_pdf_only, &v.shortcut_bibkey)?;
    (v.shortcut_pdf_only, v.shortcut_bibkey) = shortcuts;
    let previous = extract_portable_config(cfg, creds)?;
    let old = cfg.clone();
    v.webdav_folder = folder;
    sync_storage_cloud(cfg, v);
    sync_integrations_prefs(cfg, v);
    v.theme_id.clone_from(&cfg.theme_preset);
    normalize_active_model(cfg);
    v.active_provider_id.clone_from(&cfg.active_provider_id);
    v.active_model.clone_from(&cfg.active_model);
    remove_changed_provider_keys(&old, cfg, creds)?;
    flush_secret_drafts(v, creds)?;
    advance_version(&previous, cfg, creds)
}

/// 保存设置与凭据草稿，失败保留原状态。
pub(crate) fn save_view_settings(dir: &Path, cfg: &mut AppSettings, ui: &mut litboard_ui::UiViewState, creds: &dyn CredentialStore) -> Result<(), String> {
    crate::app_settings::check_writable(dir, cfg)?;
    let mut next = cfg.clone();
    if ui.workspace_window_id == 0 { next.capture_layout(ui); }
    let mut view = ui.settings.clone();
    let staged = CredentialChanges::new(creds);
    sync_view_to_settings(&mut next, &mut view, &staged)?;
    staged.commit(|| if next == *cfg && dir.join("settings.json").is_file() { Ok(()) } else { save_settings_atomic(dir, &next) })?;
    *cfg = next;
    ui.settings = view;
    Ok(())
}

/// 写回「数据管理」与「云同步」字段。
fn sync_storage_cloud(cfg: &mut AppSettings, v: &SettingsViewState) {
    cfg.config_dir = v.config_dir.trim().to_owned();
    cfg.library_dir = v.library_dir.trim().to_owned();
    cfg.agent_session_root = v.agent_session_root.trim().to_owned();
    cfg.zotero_dir = v.zotero_dir.trim().to_owned();
    cfg.zotero_webdav_folder = v.zotero_webdav_folder.trim().to_owned();
    cfg.webdav_url = v.webdav_url.trim().to_owned();
    cfg.webdav_user = v.webdav_user.trim().to_owned();
    cfg.webdav_folder.clone_from(&v.webdav_folder);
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
    sync_preferences(cfg, v);
}

/// 保存界面和检索偏好。
fn sync_preferences(cfg: &mut AppSettings, v: &SettingsViewState) {
    cfg.openalex_email = v.openalex_email.trim().to_owned();
    cfg.set_theme_id(&v.theme_id);
    cfg.language = v.language_id.clone();
    cfg.font_scale_pct = litboard_ui::settings_state::font_scale(v.font_scale_pct);
    cfg.reduce_motion = v.reduce_motion;
    cfg.new_library_tab_location = v.new_library_tab_location;
    cfg.tab_title_format = v.tab_title_format;
    cfg.open_reader_in_window = v.open_reader_in_window;
    cfg.open_note_in_window = v.open_note_in_window;
    cfg.shortcut_pdf_only.clone_from(&v.shortcut_pdf_only);
    cfg.shortcut_bibkey.clone_from(&v.shortcut_bibkey);
    cfg.providers = v.providers.iter().map(|p| AiProviderConfig {
        id: p.id.clone(), name: p.name.clone(), protocol: p.protocol.clone(),
        base_url: p.base_url.clone(), models: p.models.clone(),
    }).collect();
}

/// 将非空凭据草稿写入独立 `CredentialStore` 并清空明文草稿缓冲。
fn flush_secret_drafts(v: &mut SettingsViewState, creds: &dyn CredentialStore) -> Result<(), String> {
    let rank_key = if v.rank_provider == "easyscholar" { CRED_RANK_EASYSCHOLAR } else { CRED_RANK_SCIGREAT };
    let tr_key = cred_translator_key(&v.translator_provider);
    let pairs = [
        (CRED_WEBDAV_PASS, &mut v.webdav_password_draft),
        (tr_key.as_str(), &mut v.translator_key_draft),
        (rank_key, &mut v.rank_key_draft),
        (CRED_OPENALEX, &mut v.openalex_key_draft),
        (CRED_WANFANG, &mut v.wanfang_key_draft),
        (CRED_S2, &mut v.s2_key_draft),
        (CRED_ELSEVIER, &mut v.elsevier_key_draft),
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
