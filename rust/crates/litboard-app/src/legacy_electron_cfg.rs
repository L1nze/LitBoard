//! 首次启动单向迁移 Electron `integrations.json`、DPAPI 密钥与 SQLite `settings`。

use crate::app_settings::{AiProviderConfig, AppSettings, preset_from_theme_id, save_settings_atomic};
use crate::cred_vault::{
    CRED_ELSEVIER, CRED_EMBED, CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT, CRED_S2,
    CRED_TINYFISH, CRED_WEBDAV_PASS, cred_ai_provider_key, cred_translator_key,
};
use crate::data_bootstrap::{LOCATOR_FILE, resolve_startup_data_paths};
use litboard_platform::CredentialStore;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// 当 `settings.json` 不存在时，单向迁移 Electron 配置与凭据。
pub fn migrate_electron_config_if_needed(
    config_dir: &Path,
    library_dir: &Path,
    bootstrap_dir: Option<&Path>,
    credentials: &dyn CredentialStore,
) -> Result<bool, String> {
    if config_dir.join("settings.json").exists() {
        return Ok(false);
    }
    let integ = load_integrations_json(config_dir);
    let locator_root = bootstrap_dir.filter(|d| d.join(LOCATOR_FILE).is_file())
        .or_else(|| config_dir.join(LOCATOR_FILE).is_file().then_some(config_dir));
    let db_prefs = read_sqlite_settings(library_dir);
    if integ.is_none() && locator_root.is_none() && db_prefs.is_empty() {
        return Ok(false);
    }
    let (cfg, encrypted) = build_migrated_settings(config_dir, library_dir, locator_root, integ.as_ref(), &db_prefs);
    for (slot, secret) in decrypt_dpapi_batch(&encrypted) {
        if !secret.is_empty() { let _ = credentials.set(&slot, &secret); }
    }
    save_settings_atomic(config_dir, &cfg)?;
    Ok(true)
}

/// 合并定位文件、`integrations.json` 与库表偏好为设置与密文表。
fn build_migrated_settings(
    config_dir: &Path, library_dir: &Path, locator_root: Option<&Path>,
    integ: Option<&Value>, db_prefs: &BTreeMap<String, Value>,
) -> (AppSettings, BTreeMap<String, String>) {
    let mut cfg = AppSettings {
        config_dir: config_dir.to_string_lossy().into_owned(),
        library_dir: library_dir.to_string_lossy().into_owned(),
        ..AppSettings::default()
    };
    if let Some(root) = locator_root {
        let paths = resolve_startup_data_paths(root);
        if let Some(dir) = paths.backup_dir { cfg.backup_dir = dir.to_string_lossy().into_owned(); }
        cfg.backup_keep_limit = paths.backup_keep;
    }
    let mut encrypted = BTreeMap::new();
    if let Some(raw) = integ {
        apply_integrations_fields(raw, &mut cfg);
        collect_secret_slots(raw, &cfg, &mut encrypted);
    }
    apply_sqlite_prefs(db_prefs, &mut cfg);
    (cfg, encrypted)
}

/// 读取 `integrations.json`，损坏或缺失时回退 `.bak`。
fn load_integrations_json(config_dir: &Path) -> Option<Value> {
    for name in ["integrations.json", "integrations.json.bak"] {
        if let Ok(text) = fs::read_to_string(config_dir.join(name))
            && let Ok(val) = serde_json::from_str::<Value>(&text)
            && val.is_object()
        {
            return Some(val);
        }
    }
    None
}

/// 只读读取 Electron `litboard.sqlite` 的 `settings` 表键值。
fn read_sqlite_settings(library_dir: &Path) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let db_path = library_dir.join("litboard.sqlite");
    if !db_path.is_file() { return out; }
    let Ok(conn) = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY) else { return out; };
    let Ok(mut stmt) = conn.prepare("SELECT key, value FROM settings") else { return out; };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) else { return out; };
    for (k, raw) in rows.flatten() {
        out.insert(k, serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)));
    }
    out
}

/// 将 `integrations.json` 非敏感配置映射到 `AppSettings`。
fn apply_integrations_fields(raw: &Value, cfg: &mut AppSettings) {
    set_str(raw, "nutstoreUrl", &mut cfg.webdav_url);
    set_str(raw, "nutstoreUser", &mut cfg.webdav_user);
    if let Some(f) = str_field(raw, "nutstoreFolder") {
        let clean = f.trim_matches('/').trim_matches('\\');
        if !clean.is_empty() { cfg.webdav_folder = clean.to_owned(); }
    }
    if let Some(p) = str_field(raw, "nutstorePacing") && matches!(p, "free" | "pro" | "unlimited") {
        cfg.webdav_pacing = p.to_owned();
    }
    set_str(raw, "zoteroDataDir", &mut cfg.zotero_dir);
    set_str(raw, "zoteroWebDavFolder", &mut cfg.zotero_webdav_folder);
    set_str(raw, "bibExportPath", &mut cfg.bib_export_path);
    set_str(raw, "renameTemplate", &mut cfg.pdf_rename_template);
    if let Some(b) = raw.get("autoRenameOnImport").and_then(Value::as_bool) { cfg.auto_rename_on_import = b; }
    apply_service_fields(raw, cfg);
    apply_agent_fields(raw, cfg);
}

/// 映射翻译、分区、OpenAlex 与向量嵌入非敏感字段。
fn apply_service_fields(raw: &Value, cfg: &mut AppSettings) {
    set_str(raw, "translatorProvider", &mut cfg.translator_provider);
    set_str(raw, "translatorModel", &mut cfg.translator_model);
    if let Some(t) = str_field(raw, "translatorTarget") && matches!(t, "zh" | "en") { cfg.translator_target = t.to_owned(); }
    if let Some(r) = str_field(raw, "rankProvider") && matches!(r, "scigreat" | "easyscholar") { cfg.rank_provider = r.to_owned(); }
    set_str(raw, "openalexEmail", &mut cfg.openalex_email);
    set_str(raw, "embedProvider", &mut cfg.embed_provider);
    set_str(raw, "embedBaseUrl", &mut cfg.embed_base_url);
    set_str(raw, "embedModel", &mut cfg.embed_model);
}

/// 映射 AI 服务商清单、激活模型与 token 预算。
fn apply_agent_fields(raw: &Value, cfg: &mut AppSettings) {
    if let Some(n) = raw.get("agentContextTokens").and_then(Value::as_u64) && n > 0 {
        cfg.context_tokens = n.min(u64::from(u32::MAX)) as u32;
    }
    if let Some(n) = raw.get("agentMaxOutputTokens").and_then(Value::as_u64) && n > 0 {
        cfg.max_output_tokens = n.min(u64::from(u32::MAX)) as u32;
    }
    if let Some(arr) = raw.get("agentProviders").and_then(Value::as_array) && !arr.is_empty() {
        map_agent_provider_array(raw, arr, cfg);
        return;
    }
    let (base, model, dialect) = (
        str_field(raw, "agentBaseUrl").unwrap_or(""),
        str_field(raw, "agentModel").unwrap_or(""),
        str_field(raw, "agentApiDialect").unwrap_or(""),
    );
    if base.is_empty() && model.is_empty() && dialect.is_empty() { return; }
    let models = if model.is_empty() { Vec::new() } else { vec![model.to_owned()] };
    cfg.providers = vec![AiProviderConfig {
        id: "default".into(), name: "默认服务商".into(),
        protocol: map_dialect(dialect, base), base_url: base.to_owned(), models,
    }];
    cfg.active_provider_id = "default".into();
    if !model.is_empty() { cfg.active_model = model.to_owned(); }
}

/// 将 `agentProviders` 数组与激活服务商映射到 `AppSettings`。
fn map_agent_provider_array(raw: &Value, arr: &[Value], cfg: &mut AppSettings) {
    let mut providers = Vec::new();
    let mut active_models = BTreeMap::new();
    for (idx, item) in arr.iter().enumerate() {
        let id = str_field(item, "id").map(str::to_owned)
            .unwrap_or_else(|| if idx == 0 { "default".into() } else { format!("provider_{idx}") });
        let base_url = str_field(item, "baseUrl").unwrap_or("").to_owned();
        let dialect = str_field(item, "dialect").unwrap_or("");
        let name = str_field(item, "name").unwrap_or(&id).to_owned();
        let mut models = parse_models_array(item.get("models"));
        if let Some(am) = str_field(item, "activeModel") {
            if !models.iter().any(|m| m == am) { models.push(am.to_owned()); }
            active_models.insert(id.clone(), am.to_owned());
        }
        providers.push(AiProviderConfig { id, name, protocol: map_dialect(dialect, &base_url), base_url, models });
    }
    if providers.is_empty() { return; }
    let wanted = str_field(raw, "agentActiveProviderId").unwrap_or("");
    let active_id = providers.iter().find(|p| p.id == wanted).map_or(&providers[0].id, |p| &p.id).clone();
    let active_model = active_models.get(&active_id).cloned()
        .or_else(|| str_field(raw, "agentModel").map(str::to_owned))
        .or_else(|| providers.iter().find(|p| p.id == active_id).and_then(|p| p.models.first().cloned()))
        .unwrap_or_default();
    cfg.providers = providers;
    cfg.active_provider_id = active_id;
    if !active_model.is_empty() { cfg.active_model = active_model; }
}

/// 将 SQLite `settings` 表主题、语言与同步偏好写入 `AppSettings`。
fn apply_sqlite_prefs(prefs: &BTreeMap<String, Value>, cfg: &mut AppSettings) {
    if let Some(t) = prefs.get("theme").or_else(|| prefs.get("litboard.theme")).and_then(Value::as_str).map(str::trim)
        && !t.is_empty()
    {
        cfg.theme_preset = t.to_owned();
        cfg.appearance = if t == "auto" { "system" } else if preset_from_theme_id(t).is_dark() { "dark" } else { "light" }.into();
    }
    if let Some(l) = prefs.get("uiLang").or_else(|| prefs.get("language")).and_then(Value::as_str).map(str::trim)
        && !l.is_empty()
    {
        cfg.language = if l.eq_ignore_ascii_case("en") || l.eq_ignore_ascii_case("en-us") { "en" } else { "zh-CN" }.into();
    }
    if let Some(b) = prefs.get("autoSyncEnabled").or_else(|| prefs.get("autoSync")).and_then(Value::as_bool) { cfg.auto_sync = b; }
    if let Some(b) = prefs.get("translatorAutoTranslate").and_then(Value::as_bool) { cfg.auto_translate = b; }
    if let Some(b) = prefs.get("autoCompactEnabled").and_then(Value::as_bool) { cfg.auto_compact = b; }
    if let Some(b) = prefs.get("agentShowSuggestions").and_then(Value::as_bool) { cfg.show_suggestions = b; }
    if let Some(b) = prefs.get("agentSteeringQueue").and_then(Value::as_bool) { cfg.allow_steering = b; }
    if let Some(b) = prefs.get("webSearchEnabled").and_then(Value::as_bool) { cfg.web_search_enabled = b; }
    if let Some(s) = prefs.get("agentSessionRoot").and_then(Value::as_str) && !s.trim().is_empty() {
        cfg.agent_session_root = s.trim().to_owned();
    }
}

/// 收集非空 Base64 密文字段并绑定到 Rust 凭据键。
fn collect_secret_slots(raw: &Value, cfg: &AppSettings, out: &mut BTreeMap<String, String>) {
    let tr_slot = cred_translator_key(&cfg.translator_provider);
    for (field, slot) in [
        ("nutstorePassword", CRED_WEBDAV_PASS), ("translatorApiKey", tr_slot.as_str()),
        ("scigreatApiKey", CRED_RANK_SCIGREAT), ("easyscholarApiKey", CRED_RANK_EASYSCHOLAR),
        ("openalexApiKey", CRED_OPENALEX), ("semanticscholarApiKey", CRED_S2),
        ("elsevierApiKey", CRED_ELSEVIER), ("tinyfishApiKey", CRED_TINYFISH), ("embedApiKey", CRED_EMBED),
    ] {
        if let Some(b64) = str_field(raw, field) { out.insert(slot.to_owned(), b64.to_owned()); }
    }
    if let Some(arr) = raw.get("agentProviders").and_then(Value::as_array) {
        for (idx, item) in arr.iter().enumerate() {
            let id = str_field(item, "id").map(str::to_owned)
                .unwrap_or_else(|| if idx == 0 { "default".into() } else { format!("provider_{idx}") });
            if let Some(b64) = str_field(item, "apiKey") { out.insert(cred_ai_provider_key(&id), b64.to_owned()); }
        }
    }
    if let Some(b64) = str_field(raw, "agentApiKey") {
        out.entry(cred_ai_provider_key(&cfg.active_provider_id)).or_insert_with(|| b64.to_owned());
    }
}

/// 在 Windows 上通过单次无窗口 PowerShell 批量解密 DPAPI 密文。
#[cfg(windows)]
fn decrypt_dpapi_batch(encrypted: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const PS: &str = concat!(
        "[Console]::InputEncoding=[Text.Encoding]::UTF8;[Console]::OutputEncoding=[Text.Encoding]::UTF8;",
        "Add-Type -AssemblyName System.Security;$in=ConvertFrom-Json ([Console]::In.ReadToEnd());$out=@{};",
        "foreach($p in $in.PSObject.Properties){try{$b=[Convert]::FromBase64String([string]$p.Value);",
        "$u=[Security.Cryptography.ProtectedData]::Unprotect($b,$null,'CurrentUser');",
        "$out[$p.Name]=[Text.Encoding]::UTF8.GetString($u)}catch{}};ConvertTo-Json $out -Compress"
    );
    if encrypted.is_empty() { return BTreeMap::new(); }
    let Ok(payload) = serde_json::to_vec(encrypted) else { return BTreeMap::new(); };
    let Ok(mut child) = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", PS])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW).spawn()
    else { return BTreeMap::new(); };
    if let Some(mut stdin) = child.stdin.take() { let _ = stdin.write_all(&payload); }
    let Ok(output) = child.wait_with_output() else { return BTreeMap::new(); };
    if !output.status.success() { return BTreeMap::new(); }
    serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim()).unwrap_or_default()
}

/// 非 Windows 平台跳过 DPAPI 解密。
#[cfg(not(windows))]
fn decrypt_dpapi_batch(_encrypted: &BTreeMap<String, String>) -> BTreeMap<String, String> { BTreeMap::new() }

/// 映射 Electron `agentApiDialect` 到 Rust 协议名。
fn map_dialect(dialect: &str, base_url: &str) -> String {
    match dialect.trim().to_ascii_lowercase().as_str() {
        "responses" => "openai_responses".into(),
        "messages" => "anthropic".into(),
        "chat" => "openai_chat".into(),
        _ if base_url.to_ascii_lowercase().contains("anthropic") => "anthropic".into(),
        _ => "openai_chat".into(),
    }
}

/// 解析模型名数组并去除空白重复项。
fn parse_models_array(val: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(arr) = val.and_then(Value::as_array) else { return out; };
    for item in arr {
        let s = item.as_str().or_else(|| item.get("id").and_then(Value::as_str)).unwrap_or("").trim();
        if !s.is_empty() && !out.iter().any(|m| m == s) { out.push(s.to_owned()); }
    }
    out
}

/// 提取非空裁剪字符串字段。
fn str_field<'a>(obj: &'a Value, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// 将非空字符串字段覆盖写入目标字符串。
fn set_str(obj: &Value, key: &str, target: &mut String) {
    if let Some(s) = str_field(obj, key) { *target = s.to_owned(); }
}
