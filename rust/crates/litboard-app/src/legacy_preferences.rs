//! 旧浏览器偏好合并与设置、凭据的首次提交。

use super::{build_migrated_settings, load_integrations_json, migrate_secrets, read_sqlite_settings};
use crate::app_settings::{AppSettings, save_settings_atomic};
use crate::data_bootstrap::LOCATOR_FILE;
use crate::legacy_browser_storage::{LegacyUiPreferences, read_ui_preferences};
use crate::settings_webdav::CredentialChanges;
use litboard_platform::CredentialStore;
use litboard_ui::shortcuts_handler::safe_shortcuts;
use std::fs;
use std::path::Path;

/// 仅合入已确认的浏览器偏好。
pub(super) fn apply_browser_pdf_prefs(cfg: &mut AppSettings, prefs: &LegacyUiPreferences) {
    if let Some(case) = prefs.pdf_find_case_sensitive { cfg.pdf_find_case_sensitive = case; }
    if let Some(word) = prefs.pdf_find_whole_word { cfg.pdf_find_whole_word = word; }
    if let Some(theme) = &prefs.theme {
        cfg.set_theme_id(theme);
    }
    if let Some(size) = prefs.font_scale_pct { cfg.font_scale_pct = litboard_ui::settings_state::font_scale(size); }
    let pdf = prefs.pdf_only_shortcut.as_deref().unwrap_or(&cfg.shortcut_pdf_only);
    let bib = prefs.bibkey_shortcut.as_deref().unwrap_or(&cfg.shortcut_bibkey);
    (cfg.shortcut_pdf_only, cfg.shortcut_bibkey) = safe_shortcuts(pdf, bib);
    cfg.layout.import(prefs);
}

/// 浏览器暂不可用时保留其他迁移值供本次使用。
pub(crate) fn migrate(
    config: &Path, library: &Path, bootstrap: Option<&Path>, credentials: &dyn CredentialStore,
    temporary: &mut Option<AppSettings>,
) -> Result<bool, String> {
    let pending = config.join(".credentials-migration-pending");
    let path = config.join("settings.json");
    let configured = path.try_exists().map_err(|e| e.to_string())?;
    if configured && !path.is_file() { return Err("settings.json 不是普通文件，请检查设置目录".into()); }
    if configured && !pending.exists() { return Ok(false); }
    let integ = load_integrations_json(config);
    let locator = bootstrap.filter(|d| d.join(LOCATOR_FILE).is_file())
        .or_else(|| config.join(LOCATOR_FILE).is_file().then_some(config));
    let prefs = read_sqlite_settings(library);
    let browser = read_ui_preferences(config, library, bootstrap);
    if integ.is_none() && locator.is_none() && prefs.is_empty() && matches!(browser, Ok(None)) { return Ok(false); }
    let (mut cfg, encrypted) = build_migrated_settings(config, library, locator, integ.as_ref(), &prefs);
    if let Ok(Some(prefs)) = &browser { apply_browser_pdf_prefs(&mut cfg, prefs); }
    let staged = CredentialChanges::new(credentials);
    if !encrypted.is_empty() {
        fs::write(&pending, []).map_err(|e| e.to_string())?;
        migrate_secrets(&staged, &encrypted, config, bootstrap)?;
    }
    if let Some(raw) = &integ { crate::settings_webdav::migrate_portable_extensions(raw, &staged)?; }
    staged.commit(|| if !configured && browser.is_ok() { save_settings_atomic(config, &cfg) } else { Ok(()) })?;
    if let Err(err) = browser { *temporary = Some(cfg); return Err(err); }
    if pending.exists() { fs::remove_file(pending).map_err(|e| e.to_string())?; }
    Ok(true)
}
