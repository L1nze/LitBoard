//! 依据便携版本合并配置，凭据限定在对应服务商身份内。
use super::{PortableAgentProvider, PortableConfigMerge, PortableConfigPayload, supported_extra};
use serde_json::Value;

/// 优先采用最新版本并保留同源非空凭据。
pub fn merge_portable_configs(local: &PortableConfigPayload, remote: &PortableConfigPayload) -> PortableConfigMerge {
    let remote_newer = remote.updated_at >= local.updated_at;
    let (primary, secondary) = if remote_newer || local.prefer_remote_on_first_pull { (remote, local) } else { (local, remote) };
    let (newer, older) = if remote_newer { (remote, local) } else { (local, remote) };
    let mut merged = primary.clone();
    fill_missing(&mut merged, secondary);
    merged.version = merged.version.max(secondary.version);
    normalize_active_provider(&mut merged);
    for (key, value) in &secondary.extra {
        if supported_extra(key) { merged.extra.entry(key.clone()).or_insert_with(|| value.clone()); }
    }
    set_root_model(&mut merged);
    merged.agent_providers = merge_providers(&merged.agent_providers, newer, older);
    update_root_model(&mut merged);
    merge_credentials(&mut merged, newer, older);
    merged.retain_supported_extensions();
    merged.prefer_remote_on_first_pull = false;
    merged.source_revision = None;
    let should_upload_remote = !same_content(&merged, remote);
    merged.updated_at = local.updated_at.max(remote.updated_at);
    if should_upload_remote { merged.updated_at = merged.updated_at.saturating_add(1); }
    let local_changed = !same_content(&merged, local) || merged.updated_at != local.updated_at || local.prefer_remote_on_first_pull;
    PortableConfigMerge { merged, should_upload_remote, local_changed }
}

/// 补齐旧载荷中缺失的必需选择。
fn fill_missing(merged: &mut PortableConfigPayload, other: &PortableConfigPayload) {
    if merged.translator_provider.is_empty() && !other.translator_provider.is_empty() {
        merged.translator_provider.clone_from(&other.translator_provider);
        if merged.translator_model.is_empty() { merged.translator_model.clone_from(&other.translator_model); }
    }
    if merged.translator_target.is_empty() { merged.translator_target.clone_from(&other.translator_target); }
    if merged.rank_provider.is_empty() { merged.rank_provider.clone_from(&other.rank_provider); }
    if merged.zotero_web_dav_folder.is_empty() { merged.zotero_web_dav_folder.clone_from(&other.zotero_web_dav_folder); }
    if merged.version < 2 {
        if merged.rename_template.is_empty() { merged.rename_template.clone_from(&other.rename_template); }
        if merged.openalex_email.is_empty() { merged.openalex_email.clone_from(&other.openalex_email); }
    }
    if merged.agent_providers.is_empty() {
        merged.agent_providers.clone_from(&other.agent_providers);
        merged.agent_active_provider_id.clone_from(&other.agent_active_provider_id);
    } else if merged.agent_active_provider_id.is_empty() {
        merged.agent_active_provider_id.clone_from(&other.agent_active_provider_id);
    }
}

/// 仅在同一翻译商内合并非空密钥。
fn translator_key(merged: &PortableConfigPayload, config: &PortableConfigPayload) -> String {
    if config.translator_provider != merged.translator_provider { return String::new(); }
    if let (Some(a), Some(b)) = (translator_endpoint(config), translator_endpoint(merged))
        && !a.same_endpoint(b) { return String::new(); }
    config.translator_api_key.clone()
}

/// 识别自定义翻译服务所绑定的 AI 地址。
fn translator_endpoint(cfg: &PortableConfigPayload) -> Option<&PortableAgentProvider> {
    if !matches!(cfg.translator_provider.as_str(), "openai" | "deepseek" | "qwen" | "llm") { return None; }
    cfg.agent_providers.iter().find(|p| p.id.eq_ignore_ascii_case(&cfg.translator_provider))
        .or_else(|| cfg.agent_providers.iter().find(|p| p.id == cfg.agent_active_provider_id))
        .or_else(|| cfg.agent_providers.first())
}

/// 对各独立凭据槽保留最新的非空值。
fn merge_credentials(merged: &mut PortableConfigPayload, newer: &PortableConfigPayload, older: &PortableConfigPayload) {
    merged.translator_api_key = nonempty(&translator_key(merged, newer), &translator_key(merged, older));
    merged.scigreat_api_key = nonempty(&newer.scigreat_api_key, &older.scigreat_api_key);
    merged.easyscholar_api_key = nonempty(&newer.easyscholar_api_key, &older.easyscholar_api_key);
    merged.openalex_api_key = nonempty(&newer.openalex_api_key, &older.openalex_api_key);
    merged.elsevier_api_key = nonempty(&newer.elsevier_api_key, &older.elsevier_api_key);
    merged.semanticscholar_api_key = nonempty(&newer.semanticscholar_api_key, &older.semanticscholar_api_key);
}

/// 空值保留另一端非空凭据。
fn nonempty(primary: &str, fallback: &str) -> String {
    if primary.is_empty() { fallback.to_owned() } else { primary.to_owned() }
}

/// 仅合并同一协议和地址的服务商凭据。
fn merge_providers(providers: &[PortableAgentProvider], newer: &PortableConfigPayload, older: &PortableConfigPayload) -> Vec<PortableAgentProvider> {
    providers.iter().map(|provider| {
        let mut next = provider.clone();
        let latest = newer.agent_providers.iter().find(|p| p.same_endpoint(provider));
        let previous = older.agent_providers.iter().find(|p| p.same_endpoint(provider));
        next.api_key = nonempty(latest.map_or("", |p| p.api_key.as_str()), previous.map_or("", |p| p.api_key.as_str()));
        for source in [latest, previous].into_iter().flatten() {
            for (key, value) in &source.extra {
                if supported_extra(key) { next.extra.entry(key.clone()).or_insert_with(|| value.clone()); }
            }
        }
        next.protocol = next.effective_protocol().to_owned();
        let dialect = match next.protocol.as_str() { "anthropic" => "messages", "openai_responses" => "responses", _ => "chat" };
        next.extra.insert("dialect".into(), Value::String(dialect.into()));
        let wanted = next.extra.get("activeModel").and_then(Value::as_str).unwrap_or("");
        let model = if wanted.is_empty() || (!next.models.is_empty() && !next.models.iter().any(|m| m == wanted)) {
            next.models.first().cloned().unwrap_or_default()
        } else { wanted.to_owned() };
        next.extra.insert("activeModel".into(), Value::String(model));
        next.extra.retain(|key, _| supported_extra(key));
        next
    }).collect()
}

/// 核对激活服务商仍在当前清单。
fn normalize_active_provider(config: &mut PortableConfigPayload) {
    if !config.agent_providers.iter().any(|p| p.id == config.agent_active_provider_id) {
        config.agent_active_provider_id = config.agent_providers.first().map_or(String::new(), |p| p.id.clone());
    }
}

/// 兼容旧版顶层激活模型字段。
fn set_root_model(config: &mut PortableConfigPayload) {
    if let Some(model) = config.extra.get("activeModel")
        && let Some(p) = config.agent_providers.iter_mut().find(|p| p.id == config.agent_active_provider_id) {
        p.extra.entry("activeModel".into()).or_insert_with(|| model.clone());
    }
}

/// 顶层兼容字段与服务商模型保持一致。
fn update_root_model(config: &mut PortableConfigPayload) {
    if let Some(model) = config.extra.get_mut("activeModel")
        && let Some(active) = config.agent_providers.iter().find(|p| p.id == config.agent_active_provider_id)
        && let Some(wanted) = active.extra.get("activeModel") {
        model.clone_from(wanted);
    }
}

/// 比较正文及保留扩展字段，排除本机元数据。
fn same_content(a: &PortableConfigPayload, b: &PortableConfigPayload) -> bool {
    let mut a = a.clone();
    let mut b = b.clone();
    for cfg in [&mut a, &mut b] {
        cfg.updated_at = 0;
        cfg.prefer_remote_on_first_pull = false;
        cfg.source_revision = None;
    }
    a == b
}
