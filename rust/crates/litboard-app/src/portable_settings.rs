//! 便携配置与桌面设置、受保护凭据的转换及版本维护。
use crate::app_settings::{AiProviderConfig, AppSettings, save_settings_atomic};
use crate::cred_vault::{CRED_ELSEVIER, CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT, CRED_S2, cred_ai_provider_key, cred_translator_key};
use litboard_platform::CredentialStore;
use litboard_sync::{PortableAgentProvider, PortableConfigPayload, unix_now_ms};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet}, path::Path};

#[path = "portable_credential_changes.rs"]
mod changes;
pub(crate) use changes::CredentialChanges;
const EXTRA_SLOT: &str = "portable:extensions";
type Fields = BTreeMap<String, Value>;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Extensions {
    payload: Fields,
    providers: BTreeMap<String, Fields>,
}

/// 读取受保护凭据，失败时停止同步。
fn get(creds: &dyn CredentialStore, key: &str) -> Result<String, String> {
    creds.get(key).map(Option::unwrap_or_default).map_err(|_| format!("读取凭据失败：{key}"))
}

/// 读取独立保存的旧版兼容字段。
fn read_extensions(creds: &dyn CredentialStore) -> Result<Extensions, String> {
    let raw = get(creds, EXTRA_SLOT)?;
    if raw.is_empty() { Ok(Extensions::default()) }
    else { serde_json::from_str(&raw).map_err(|_| "读取便携扩展配置失败".into()) }
}

/// 保留未知字段于加密凭据库内。
fn write_extensions(creds: &dyn CredentialStore, merged: &PortableConfigPayload) -> Result<(), String> {
    let mut safe = merged.clone();
    safe.retain_supported_extensions();
    let metadata = Extensions { payload: safe.extra, providers: safe.agent_providers.into_iter().map(|p| (p.id, p.extra)).collect() };
    let raw = serde_json::to_string(&metadata).map_err(|_| "编码便携扩展配置失败")?;
    set(creds, EXTRA_SLOT, &raw)
}

/// 从设定与凭据提取完整的便携配置。
pub fn extract_portable_config(cfg: &AppSettings, creds: &dyn CredentialStore) -> Result<PortableConfigPayload, String> {
    let mut metadata = read_extensions(creds)?;
    let agent_providers = cfg.providers.iter().map(|p| extract_provider(cfg, p, creds, metadata.providers.remove(&p.id).unwrap_or_default())).collect::<Result<_, _>>()?;
    if metadata.payload.contains_key("activeModel") { metadata.payload.insert("activeModel".into(), Value::String(cfg.active_model.clone())); }
    let mut payload = PortableConfigPayload {
        version: 2, updated_at: cfg.config_updated_at,
        translator_provider: cfg.translator_provider.clone(), translator_model: cfg.translator_model.clone(),
        translator_target: cfg.translator_target.clone(), translator_api_key: get(creds, &cred_translator_key(&cfg.translator_provider))?,
        scigreat_api_key: get(creds, CRED_RANK_SCIGREAT)?, easyscholar_api_key: get(creds, CRED_RANK_EASYSCHOLAR)?,
        agent_providers, agent_active_provider_id: cfg.active_provider_id.clone(),
        openalex_email: cfg.openalex_email.clone(), openalex_api_key: get(creds, CRED_OPENALEX)?,
        elsevier_api_key: get(creds, CRED_ELSEVIER)?, semanticscholar_api_key: get(creds, CRED_S2)?,
        rank_provider: cfg.rank_provider.clone(), zotero_web_dav_folder: cfg.zotero_webdav_folder.clone(),
        rename_template: cfg.pdf_rename_template.clone(), extra: metadata.payload,
        prefer_remote_on_first_pull: cfg.portable_first_pull, source_revision: None,
    };
    payload.retain_supported_extensions();
    Ok(payload)
}

/// 映射服务商及旧版激活模型字段。
fn extract_provider(cfg: &AppSettings, p: &AiProviderConfig, creds: &dyn CredentialStore, mut extra: Fields) -> Result<PortableAgentProvider, String> {
    let dialect = match p.protocol.as_str() { "anthropic" => "messages", "openai_responses" => "responses", _ => "chat" };
    extra.insert("dialect".into(), Value::String(dialect.into()));
    let wanted = if cfg.active_provider_id == p.id { &cfg.active_model } else { extra.get("activeModel").and_then(Value::as_str).unwrap_or("") };
    let model = selected_model(wanted, &p.models);
    extra.insert("activeModel".into(), Value::String(model));
    Ok(PortableAgentProvider { id: p.id.clone(), name: p.name.clone(), protocol: p.protocol.clone(), base_url: p.base_url.clone(), models: p.models.clone(), api_key: get(creds, &cred_ai_provider_key(&p.id))?, extra })
}

/// 优先保留仍然有效的激活模型。
fn selected_model(wanted: &str, models: &[String]) -> String {
    if !wanted.is_empty() && (models.is_empty() || models.iter().any(|m| m == wanted)) { wanted.to_owned() }
    else { models.first().cloned().unwrap_or_default() }
}

/// 确保激活服务商和模型与清单一致。
pub(crate) fn normalize_active_model(cfg: &mut AppSettings) {
    if !cfg.providers.iter().any(|p| p.id == cfg.active_provider_id) {
        cfg.active_provider_id = cfg.providers.first().map_or(String::new(), |p| p.id.clone());
        cfg.active_model.clear();
    }
    if let Some(provider) = cfg.providers.iter().find(|p| p.id == cfg.active_provider_id) {
        cfg.active_model = selected_model(&cfg.active_model, &provider.models);
    }
}

/// 清除换地址或删除的服务商旧凭据。
pub(crate) fn remove_changed_provider_keys(old: &AppSettings, next: &AppSettings, creds: &dyn CredentialStore) -> Result<(), String> {
    clear_translator_keys(old, next, creds)?;
    let mut extensions = read_extensions(creds)?;
    let mut changed = false;
    for p in &old.providers {
        if !next.providers.iter().any(|n| n.id == p.id && n.protocol == p.protocol && n.base_url.trim().trim_end_matches('/') == p.base_url.trim().trim_end_matches('/')) {
            let slot = cred_ai_provider_key(&p.id);
            creds.delete(&slot).map_err(|_| format!("清除旧凭据失败：{slot}"))?;
            changed |= extensions.providers.remove(&p.id).is_some();
        }
    }
    if changed {
        let raw = serde_json::to_string(&extensions).map_err(|_| "编码便携扩展配置失败")?;
        set(creds, EXTRA_SLOT, &raw)?;
    }
    Ok(())
}

/// 清除被切换 AI 地址绑定的独立翻译凭据。
fn clear_translator_keys(old: &AppSettings, next: &AppSettings, creds: &dyn CredentialStore) -> Result<(), String> {
    for id in ["openai", "deepseek", "qwen", "llm"] {
        let before = translator_endpoint(old, id);
        let after = translator_endpoint(next, id);
        if before != after {
            let slot = cred_translator_key(id);
            creds.delete(&slot).map_err(|_| format!("清除旧凭据失败：{slot}"))?;
        }
    }
    Ok(())
}

/// 返回翻译服务当前绑定的地址与协议。
fn translator_endpoint<'a>(cfg: &'a AppSettings, id: &str) -> Option<(&'a str, &'a str, &'a str)> {
    cfg.providers.iter().find(|p| p.id.eq_ignore_ascii_case(id))
        .or_else(|| cfg.providers.iter().find(|p| p.id == cfg.active_provider_id))
        .or_else(|| cfg.providers.first()).map(|p| (p.id.as_str(), p.base_url.trim().trim_end_matches('/'), p.protocol.as_str()))
}

/// 仅在便携正文或凭据有变化时推进版本。
pub(crate) fn advance_version(previous: &PortableConfigPayload, next: &mut AppSettings, creds: &dyn CredentialStore) -> Result<(), String> {
    let current = extract_portable_config(next, creds)?;
    if &current == previous { return Ok(()); }
    next.config_updated_at = previous.updated_at.checked_add(1).ok_or("便携配置版本已达上限")?.max(unix_now_ms() as i64);
    if choices(previous) != choices(&current) { next.portable_first_pull = false; }
    write_extensions(creds, &current)
}

/// 比较非凭据选择，保留初始独立密钥拉取。
fn choices(payload: &PortableConfigPayload) -> PortableConfigPayload {
    let mut cfg = payload.clone();
    for secret in [&mut cfg.translator_api_key, &mut cfg.easyscholar_api_key, &mut cfg.scigreat_api_key, &mut cfg.openalex_api_key, &mut cfg.elsevier_api_key, &mut cfg.semanticscholar_api_key] { secret.clear(); }
    for provider in &mut cfg.agent_providers { provider.api_key.clear(); }
    cfg
}

/// 保存局部模型变更并推进便携版本。
pub(crate) fn save_portable_settings(dir: &Path, current: &AppSettings, next: &mut AppSettings, creds: &dyn CredentialStore) -> Result<(), String> {
    let previous = extract_portable_config(current, creds)?;
    let staged = CredentialChanges::new(creds);
    normalize_active_model(next);
    remove_changed_provider_keys(current, next, &staged)?;
    advance_version(&previous, next, &staged)?;
    staged.commit(|| if *next == *current { Ok(()) } else { save_settings_atomic(dir, next) })
}

/// 安全写入非空变化凭据。
fn set(creds: &dyn CredentialStore, key: &str, value: &str) -> Result<(), String> {
    if !value.is_empty() && get(creds, key)? != value {
        creds.set(key, value).map_err(|_| format!("保存凭据失败：{key}"))?;
    }
    Ok(())
}

/// 暂存来自云端的设置和凭据，失败保留原设置。
pub fn apply_portable_config_to_app(cfg: &mut AppSettings, creds: &dyn CredentialStore, merged: &PortableConfigPayload) -> Result<(), String> {
    if merged.source_revision.is_some_and(|revision| revision != cfg.config_updated_at) || merged.updated_at < cfg.config_updated_at {
        return Err("便携配置回执已过期，请重新同步".into());
    }
    let staged = CredentialChanges::new(creds);
    let mut next = cfg.clone();
    apply_payload(&mut next, &staged, merged)?;
    staged.commit(|| Ok(()))?;
    *cfg = next;
    Ok(())
}

/// 原子保存同步结果，拒绝过期本机版本。
pub(crate) fn persist_portable_config(dir: &Path, cfg: &mut AppSettings, creds: &dyn CredentialStore, merged: &PortableConfigPayload) -> Result<(), String> {
    persist_version_guard(dir, cfg, merged)?;
    let staged = CredentialChanges::new(creds);
    let mut next = cfg.clone();
    apply_payload(&mut next, &staged, merged)?;
    staged.commit(|| if next == *cfg { Ok(()) } else { save_settings_atomic(dir, &next) })?;
    *cfg = next;
    Ok(())
}

/// 拒绝过期回写并抬高保留配置的版本。
fn persist_version_guard(dir: &Path, cfg: &mut AppSettings, merged: &PortableConfigPayload) -> Result<(), String> {
    if merged.source_revision.is_none_or(|revision| revision == cfg.config_updated_at) { return Ok(()); }
    defer_portable_result(dir, cfg, merged, "同步期间本机便携配置已修改，请重新同步")
}

/// 延迟回写并保留足以覆盖旧回执的版本。
pub(crate) fn defer_portable_result(dir: &Path, cfg: &mut AppSettings, merged: &PortableConfigPayload, message: &str) -> Result<(), String> {
    if merged.updated_at >= cfg.config_updated_at {
        let mut next = cfg.clone();
        next.config_updated_at = merged.updated_at.checked_add(1).ok_or("便携配置版本已达上限")?;
        save_settings_atomic(dir, &next)?;
        *cfg = next;
    }
    Err(message.into())
}

/// 检测尚未保存的便携凭据输入。
pub(crate) fn portable_drafts_pending(view: &litboard_ui::SettingsViewState) -> bool {
    [&view.translator_key_draft, &view.rank_key_draft, &view.openalex_key_draft, &view.elsevier_key_draft, &view.s2_key_draft]
        .iter().any(|value| !value.trim().is_empty())
        || view.providers.iter().any(|p| !p.api_key_draft.trim().is_empty())
}

/// 应用所有便携设置并排除跨服务商凭据。
fn apply_payload(cfg: &mut AppSettings, creds: &dyn CredentialStore, merged: &PortableConfigPayload) -> Result<(), String> {
    let old = cfg.clone();
    apply_choices(cfg, merged);
    remove_changed_provider_keys(&old, cfg, creds)?;
    apply_keys(cfg, creds, merged)?;
    write_extensions(creds, merged)?;
    cfg.config_updated_at = cfg.config_updated_at.max(merged.updated_at);
    cfg.portable_first_pull = false;
    Ok(())
}

/// 应用非敏感选择并更新激活模型。
fn apply_choices(cfg: &mut AppSettings, merged: &PortableConfigPayload) {
    if !merged.translator_provider.is_empty() { cfg.translator_provider.clone_from(&merged.translator_provider); }
    cfg.translator_model.clone_from(&merged.translator_model);
    if !merged.translator_target.is_empty() { cfg.translator_target.clone_from(&merged.translator_target); }
    if !merged.rank_provider.is_empty() { cfg.rank_provider.clone_from(&merged.rank_provider); }
    if !merged.zotero_web_dav_folder.is_empty() { cfg.zotero_webdav_folder.clone_from(&merged.zotero_web_dav_folder); }
    if merged.version >= 2 || !merged.openalex_email.is_empty() { cfg.openalex_email.clone_from(&merged.openalex_email); }
    if merged.version >= 2 || !merged.rename_template.is_empty() { cfg.pdf_rename_template.clone_from(&merged.rename_template); }
    if !merged.agent_providers.is_empty() {
        cfg.providers = merged.agent_providers.iter().map(|p| AiProviderConfig { id: p.id.clone(), name: p.name.clone(), protocol: p.effective_protocol().to_owned(), base_url: p.base_url.clone(), models: p.models.clone() }).collect();
        cfg.active_provider_id.clone_from(&merged.agent_active_provider_id);
        let active = merged.agent_providers.iter().find(|p| p.id == cfg.active_provider_id).unwrap_or(&merged.agent_providers[0]);
        cfg.active_model = active.extra.get("activeModel").or_else(|| merged.extra.get("activeModel")).and_then(Value::as_str).unwrap_or("").to_owned();
    }
    normalize_active_model(cfg);
}

/// 写入对应服务商凭据，拒绝重复标识。
fn apply_keys(cfg: &AppSettings, creds: &dyn CredentialStore, merged: &PortableConfigPayload) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for p in &merged.agent_providers {
        if p.id.trim().is_empty() || p.id.trim() != p.id || !seen.insert(&p.id) { return Err("便携配置含无效或重复的服务商标识".into()); }
        set(creds, &cred_ai_provider_key(&p.id), &p.api_key)?;
    }
    if merged.translator_provider == cfg.translator_provider { set(creds, &cred_translator_key(&cfg.translator_provider), &merged.translator_api_key)?; }
    for (key, value) in [(CRED_RANK_SCIGREAT, &merged.scigreat_api_key), (CRED_RANK_EASYSCHOLAR, &merged.easyscholar_api_key), (CRED_OPENALEX, &merged.openalex_api_key), (CRED_ELSEVIER, &merged.elsevier_api_key), (CRED_S2, &merged.semanticscholar_api_key)] { set(creds, key, value)?; }
    Ok(())
}

/// 迁移旧版便携扩展字段，不保存停用凭据。
pub(crate) fn migrate_portable_extensions(raw: &Value, creds: &dyn CredentialStore) -> Result<(), String> {
    let mut payload = PortableConfigPayload::default();
    for key in ["proxyPrefix", "trashRetentionDays", "autoWriteBack"] {
        if let Some(value) = raw.get(key) { payload.extra.insert(key.into(), value.clone()); }
    }
    if let Some(providers) = raw.get("agentProviders").and_then(Value::as_array) {
        let mut seen = BTreeSet::new();
        for (idx, p) in providers.iter().enumerate() {
            let id = p.get("id").and_then(Value::as_str).map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned)
                .unwrap_or_else(|| if idx == 0 { "default".into() } else { format!("provider_{idx}") });
            if !seen.insert(id.clone()) { continue; }
            let mut extra = Fields::new();
            for key in ["dialect", "activeModel"] { if let Some(value) = p.get(key) { extra.insert(key.into(), value.clone()); } }
            payload.agent_providers.push(PortableAgentProvider { id, extra, ..Default::default() });
        }
    }
    if !payload.extra.is_empty() || !payload.agent_providers.is_empty() { write_extensions(creds, &payload)?; }
    Ok(())
}
