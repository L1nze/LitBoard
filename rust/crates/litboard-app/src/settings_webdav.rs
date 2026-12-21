//! `litboard-sync` 云同步、坚果云全链路提交、便携加密配置与冲突对照执行器。

pub use crate::webdav_client::WebDavClient;

use crate::app_settings::{AiProviderConfig, AppSettings};
use crate::cred_vault::{
    CRED_ELSEVIER, CRED_EMBED, CRED_OPENALEX, CRED_RANK_EASYSCHOLAR, CRED_RANK_SCIGREAT, CRED_S2,
    CRED_TINYFISH, CRED_WEBDAV_PASS, cred_ai_provider_key, cred_translator_key,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use litboard_model::WorkspaceSnapshot;
use litboard_platform::CredentialStore;
use litboard_sync::{
    CloudMirrorPlan, ConflictChoice, FullSyncCommitParams, FullSyncCommitResult,
    MirrorApplyOptions, MirrorApplyResult, PacedTransport, PacingProfile, PinMap,
    PortableAgentProvider, PortableConfigPayload, SyncConflict, SyncError, SyncMode, SyncPlan,
    SyncPlanInput, WebDavOptions, WebDavPacer, WebDavTransport, apply_mirror_plan, apply_sync_plan,
    assert_not_rate_limited, commit_full_sync_to_webdav, create_mirror_plan, create_sync_plan,
    get_folder_pacer_state, load_asset_ledger, persist_rate_limit_pause, probe_base_url,
    read_remote_library, save_asset_ledger, set_folder_pacer_state, unix_now_ms,
    walk_remote_assets,
};
use litboard_ui::{SyncConflictItemView, SyncDialogMode, SyncDialogsState};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 后台云同步任务携带的完整 WebDAV 配置与便携设置快照。
#[derive(Debug, Clone)]
pub struct WebDavSyncEnv {
    /// WebDAV 目录与请求头配置。
    pub opts: WebDavOptions,
    /// WebDAV 根地址（用于登录探测与逐段 MKCOL）。
    pub base_url: String,
    /// 相对根地址的同步子目录路径。
    pub relative_folder: String,
    /// 本机配置目录。
    pub config_dir: PathBuf,
    /// WebDAV 应用密码（用于 `litboard-config.enc` 加解密）。
    pub password: String,
    /// 本机当前便携配置快照。
    pub portable_local: PortableConfigPayload,
    /// 是否启用节流器真实线程休眠。
    pub sleep_enabled: bool,
}

/// 根据当前设置与独立凭据库组装 `WebDavOptions`。
pub fn build_webdav_options(cfg: &AppSettings, creds: &dyn CredentialStore) -> Result<WebDavOptions, String> {
    let (opts, _, _, _) = build_webdav_parts(cfg, creds)?;
    Ok(opts)
}

/// 组装包含根地址、子目录、本机配置目录与便携配置快照的同步上下文。
pub fn build_webdav_sync_env(
    cfg: &AppSettings, creds: &dyn CredentialStore, config_dir: &Path, sleep_enabled: bool,
) -> Result<WebDavSyncEnv, String> {
    let (opts, base_url, relative_folder, password) = build_webdav_parts(cfg, creds)?;
    let portable_local = extract_portable_config(cfg, creds);
    Ok(WebDavSyncEnv { opts, base_url, relative_folder, config_dir: config_dir.to_path_buf(), password, portable_local, sleep_enabled })
}

/// 解析 WebDAV 根地址、子目录、认证头与节流档位。
fn build_webdav_parts(cfg: &AppSettings, creds: &dyn CredentialStore) -> Result<(WebDavOptions, String, String, String), String> {
    let base = cfg.webdav_url.trim().trim_end_matches('/');
    if base.is_empty() { return Err("请先填写 WebDAV 地址".into()); }
    let user = cfg.webdav_user.trim();
    let pass = creds.get(CRED_WEBDAV_PASS).map_err(|e| e.to_string())?.unwrap_or_default();
    if user.is_empty() || pass.is_empty() { return Err("请先填写 WebDAV 账号与应用密码".into()); }
    let folder = cfg.webdav_folder.trim().replace('\\', "/").trim_matches('/').to_owned();
    let folder_url = if folder.is_empty() { base.to_owned() } else { format!("{base}/{folder}") };
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".into(), format!("Basic {}", B64.encode(format!("{user}:{pass}"))));
    let pacing = match cfg.webdav_pacing.as_str() { "pro" => PacingProfile::Pro, "unlimited" => PacingProfile::Unlimited, _ => PacingProfile::Free };
    let opts = WebDavOptions {
        file_url: format!("{folder_url}/litboard-library.json"),
        attachments_url: format!("{folder_url}/attachments"),
        folder_url, headers, pacing,
    };
    Ok((opts, base.to_owned(), folder, pass))
}

/// 执行 WebDAV 登录测试：子目录尚未创建时自动探测根地址区分凭据错误与新建子目录。
pub fn test_webdav_login<T: WebDavTransport>(transport: &mut T, env: &WebDavSyncEnv) -> Result<String, String> {
    assert_not_rate_limited(&env.config_dir, &env.opts.folder_url, unix_now_ms()).map_err(|e| e.to_string())?;
    let state = handle_sync_err(read_remote_library(transport, &env.opts), env)?;
    if state.exists {
        return Ok(format!("登录成功：云端已有 {} 篇文献", state.envelope.papers.len()));
    }
    let folder_status = handle_sync_err(probe_base_url(transport, &env.opts.folder_url, &env.opts.headers), env)?;
    if (200..300).contains(&folder_status) {
        return Ok("登录成功：云端目录可访问（尚无远端库文件）".into());
    }
    if folder_status == 401 || folder_status == 403 {
        return Err(format!("WebDAV 认证失败（HTTP {folder_status}），请检查账号与应用密码"));
    }
    if folder_status == 404 || folder_status == 409 {
        let base_status = handle_sync_err(probe_base_url(transport, &env.base_url, &env.opts.headers), env)?;
        if (200..300).contains(&base_status) {
            return Ok("登录成功：云端连接正常（目标子目录将在首次同步时自动创建）".into());
        }
        if base_status == 401 || base_status == 403 {
            return Err(format!("WebDAV 认证失败（HTTP {base_status}），请检查账号与应用密码"));
        }
        return Err(format!("云端根地址不可访问（HTTP {base_status}）"));
    }
    Err(format!("云端目录探测失败（HTTP {folder_status}）"))
}

/// 只读检查云端文献与附件概览（受限流守卫与节流器保护）。
pub fn inspect_remote_summary<T: WebDavTransport>(transport: T, env: &WebDavSyncEnv) -> Result<String, String> {
    assert_not_rate_limited(&env.config_dir, &env.opts.folder_url, unix_now_ms()).map_err(|e| e.to_string())?;
    let mut ledger = load_asset_ledger(&env.config_dir);
    let mut paced = PacedTransport::new(transport, WebDavPacer::new(env.opts.pacing, get_folder_pacer_state(&ledger, &env.opts.folder_url)))
        .with_sleep_enabled(env.sleep_enabled);
    let res = read_remote_library(&mut paced, &env.opts).and_then(|state| {
        let assets = walk_remote_assets(&mut paced, &env.opts, false, None)?;
        let label = assets.map_or_else(|| "不支持列举".into(), |m| format!("{} 个", m.len()));
        Ok(format!(
            "云端：{} 篇文献 / {} 条笔记 / 附件 {}（ETag: {}）",
            state.envelope.papers.len(), state.envelope.notes.len(), label, state.etag.as_deref().unwrap_or("无")
        ))
    });
    set_folder_pacer_state(&mut ledger, &env.opts.folder_url, paced.pacer_state());
    let _ = save_asset_ledger(&env.config_dir, &ledger);
    handle_sync_err(res, env)
}

/// 从远端构建双向合并或云端恢复计划（受限流守卫与节流器保护）。
pub fn build_sync_plan_from_remote<T: WebDavTransport>(
    transport: T, env: &WebDavSyncEnv, base: Option<WorkspaceSnapshot>,
    local: WorkspaceSnapshot, pins: PinMap, mode: SyncMode, now: i64,
) -> Result<SyncPlan, String> {
    assert_not_rate_limited(&env.config_dir, &env.opts.folder_url, unix_now_ms()).map_err(|e| e.to_string())?;
    let mut ledger = load_asset_ledger(&env.config_dir);
    let mut paced = PacedTransport::new(transport, WebDavPacer::new(env.opts.pacing, get_folder_pacer_state(&ledger, &env.opts.folder_url)))
        .with_sleep_enabled(env.sleep_enabled);
    let res = read_remote_library(&mut paced, &env.opts).map(|remote| {
        create_sync_plan(&SyncPlanInput { base, local, remote: remote.envelope.to_workspace(), mode, now, remote_etag: remote.etag, pins })
    });
    set_folder_pacer_state(&mut ledger, &env.opts.folder_url, paced.pacer_state());
    let _ = save_asset_ledger(&env.config_dir, &ledger);
    handle_sync_err(res, env)
}

/// 将用户决议应用于 `SyncPlan` 并执行完整坚果云提交管线（MKCOL/备份/附件/核读/加密配置）。
pub fn apply_resolved_sync_plan<T: WebDavTransport>(
    transport: T, env: &WebDavSyncEnv, plan: &SyncPlan,
    choices: &BTreeMap<String, ConflictChoice>, allow_bulk_delete: bool,
) -> Result<FullSyncCommitResult, String> {
    let applied = apply_sync_plan(plan, choices, allow_bulk_delete).map_err(|e| e.to_string())?;
    let params = FullSyncCommitParams {
        opts: &env.opts, base_url: &env.base_url, relative_folder: &env.relative_folder,
        config_dir: &env.config_dir, password: &env.password,
        portable_local: Some(&env.portable_local), sleep_enabled: env.sleep_enabled, now_ms: unix_now_ms(),
    };
    commit_full_sync_to_webdav(transport, &params, applied, plan.remote_etag.as_deref()).map_err(|e| e.to_string())
}

/// 生成云端整理预览计划。
pub fn build_mirror_plan_from_remote<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, local: &WorkspaceSnapshot, plan_id: &str,
) -> Result<CloudMirrorPlan, String> {
    create_mirror_plan(transport, opts, local, plan_id).map_err(|e| e.to_string())
}

/// 执行云端整理计划（强制要求勾选确认）。
pub fn execute_mirror_plan<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, plan: &CloudMirrorPlan,
    local: &WorkspaceSnapshot, confirm: bool, archive_extras: bool, now_ms: i64,
) -> Result<MirrorApplyResult, String> {
    let apply_opts = MirrorApplyOptions { confirm_local_authoritative: confirm, archive_extras, now_ms };
    apply_mirror_plan(transport, opts, plan, local, apply_opts).map_err(|e| e.to_string())
}

/// 将 `SyncPlan` 填充到 UI 对照弹窗状态。
pub fn populate_plan_dialog(plan: &SyncPlan, mode: SyncDialogMode, dialogs: &mut SyncDialogsState) {
    dialogs.mode = mode;
    dialogs.title = match mode { SyncDialogMode::Restore => "从云端恢复对照", SyncDialogMode::Merge => "本机与云端同步对照", SyncDialogMode::Mirror => "以本机为准整理云端" }.into();
    dialogs.summary = format!("共比对 {} 条实体，发现 {} 项字段/实体冲突。", plan.entities.len(), plan.conflicts.len());
    dialogs.conflicts = plan.conflicts.iter().map(conflict_to_view).collect();
    dialogs.bulk_delete_warning = plan.bulk_delete_guard.triggered.then(|| format!(
        "批量删除保护：云端有效文献将减少 {} 篇（阈值 {}），请核对后再确认。",
        plan.bulk_delete_guard.removed_count, plan.bulk_delete_guard.threshold
    ));
    dialogs.allow_bulk_delete = false;
    dialogs.plan_status.clear();
    dialogs.remote_plan_open = true;
}

/// 将 `CloudMirrorPlan` 填充到 UI 对照弹窗（含二次确认开关）。
pub fn populate_mirror_dialog(plan: &CloudMirrorPlan, dialogs: &mut SyncDialogsState) {
    dialogs.mode = SyncDialogMode::Mirror;
    dialogs.title = "以本机为准整理云端".into();
    dialogs.summary = format!(
        "云端当前 {} 篇文献，多余附件 {} 项，待补齐附件 {} 项。",
        plan.baseline.envelope.papers.len(), plan.extras.len(), plan.missing_assets.len()
    );
    dialogs.conflicts.clear();
    dialogs.mirror_extras = plan.extras.iter().map(|e| e.name.clone()).collect();
    dialogs.mirror_missing = plan.missing_assets.clone();
    dialogs.mirror_cleanup_supported = plan.cleanup_supported;
    dialogs.mirror_confirm = false;
    dialogs.mirror_cleanup = false;
    dialogs.bulk_delete_warning = None;
    dialogs.plan_status.clear();
    dialogs.remote_plan_open = true;
}

/// 从本地设置与凭据库提取跨设备加密便携配置载荷。
pub fn extract_portable_config(cfg: &AppSettings, creds: &dyn CredentialStore) -> PortableConfigPayload {
    let get = |k: &str| creds.get(k).ok().flatten().unwrap_or_default();
    let agent_providers = cfg.providers.iter().map(|p| PortableAgentProvider {
        id: p.id.clone(), name: p.name.clone(), protocol: p.protocol.clone(),
        base_url: p.base_url.clone(), models: p.models.clone(),
        api_key: get(&cred_ai_provider_key(&p.id)), extra: BTreeMap::new(),
    }).collect();
    PortableConfigPayload {
        version: 2, updated_at: 0,
        translator_provider: cfg.translator_provider.clone(), translator_model: cfg.translator_model.clone(),
        translator_target: cfg.translator_target.clone(), translator_api_key: get(&cred_translator_key(&cfg.translator_provider)),
        scigreat_api_key: get(CRED_RANK_SCIGREAT), easyscholar_api_key: get(CRED_RANK_EASYSCHOLAR),
        agent_providers, agent_active_provider_id: cfg.active_provider_id.clone(),
        embed_provider: cfg.embed_provider.clone(), embed_base_url: cfg.embed_base_url.clone(),
        embed_model: cfg.embed_model.clone(), embed_api_key: get(CRED_EMBED),
        openalex_email: cfg.openalex_email.clone(), openalex_api_key: get(CRED_OPENALEX),
        elsevier_api_key: get(CRED_ELSEVIER), tinyfish_api_key: get(CRED_TINYFISH),
        semanticscholar_api_key: get(CRED_S2), rank_provider: cfg.rank_provider.clone(),
        zotero_web_dav_folder: cfg.zotero_webdav_folder.clone(), rename_template: cfg.pdf_rename_template.clone(),
        extra: BTreeMap::new(),
    }
}

/// 将合并后的便携配置非破坏写回本机设置与凭据库（空密钥绝不覆盖）。
pub fn apply_portable_config_to_app(cfg: &mut AppSettings, creds: &dyn CredentialStore, merged: &PortableConfigPayload) {
    let set_non_empty = |k: &str, v: &str| { if !v.is_empty() { let _ = creds.set(k, v); } };
    if !merged.translator_provider.is_empty() { cfg.translator_provider = merged.translator_provider.clone(); }
    if !merged.translator_model.is_empty() { cfg.translator_model = merged.translator_model.clone(); }
    if !merged.translator_target.is_empty() { cfg.translator_target = merged.translator_target.clone(); }
    set_non_empty(&cred_translator_key(&cfg.translator_provider), &merged.translator_api_key);
    set_non_empty(CRED_RANK_SCIGREAT, &merged.scigreat_api_key);
    set_non_empty(CRED_RANK_EASYSCHOLAR, &merged.easyscholar_api_key);
    set_non_empty(CRED_EMBED, &merged.embed_api_key);
    set_non_empty(CRED_OPENALEX, &merged.openalex_api_key);
    set_non_empty(CRED_ELSEVIER, &merged.elsevier_api_key);
    set_non_empty(CRED_TINYFISH, &merged.tinyfish_api_key);
    set_non_empty(CRED_S2, &merged.semanticscholar_api_key);
    if !merged.rank_provider.is_empty() { cfg.rank_provider = merged.rank_provider.clone(); }
    if !merged.openalex_email.is_empty() { cfg.openalex_email = merged.openalex_email.clone(); }
    if !merged.rename_template.is_empty() { cfg.pdf_rename_template = merged.rename_template.clone(); }
    if !merged.agent_providers.is_empty() {
        cfg.providers = merged.agent_providers.iter().map(|p| {
            set_non_empty(&cred_ai_provider_key(&p.id), &p.api_key);
            AiProviderConfig { id: p.id.clone(), name: p.name.clone(), protocol: p.protocol.clone(), base_url: p.base_url.clone(), models: p.models.clone() }
        }).collect();
    }
    if !merged.agent_active_provider_id.is_empty() { cfg.active_provider_id = merged.agent_active_provider_id.clone(); }
}

/// 持久化限流暂停状态并将 `SyncError` 转为可读错误文本。
fn handle_sync_err<T>(res: Result<T, SyncError>, env: &WebDavSyncEnv) -> Result<T, String> {
    if let Err(SyncError::RateLimited(ref pause)) = res {
        persist_rate_limit_pause(&env.config_dir, &env.opts.folder_url, pause);
    }
    res.map_err(|e| e.to_string())
}

/// 将单条同步冲突转为 UI 对照行。
fn conflict_to_view(c: &SyncConflict) -> SyncConflictItemView {
    SyncConflictItemView {
        conflict_id: c.conflict_id.clone(), collection: c.collection.as_str().to_owned(),
        entity_id: c.entity_id.clone(), field: c.field.clone().unwrap_or_else(|| "整条记录".into()),
        local_preview: summarize_json(c.local.as_ref()), remote_preview: summarize_json(c.remote.as_ref()),
        choice_local: None,
    }
}

/// 将 JSON 冲突值格式化为单行简短预览文本。
fn summarize_json(v: Option<&serde_json::Value>) -> String {
    let Some(val) = v else { return "(已删除 / 无)".into() };
    let text = match val { serde_json::Value::String(s) => s.clone(), other => other.to_string() };
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}

/// 将冲突项列表导出为美化 JSON 文本。
pub fn export_conflicts_json(items: &[SyncConflictItemView]) -> String {
    let rows: Vec<serde_json::Value> = items.iter().map(|c| serde_json::json!({
        "conflictId": c.conflict_id, "collection": c.collection, "entityId": c.entity_id, "field": c.field,
        "local": c.local_preview, "remote": c.remote_preview,
        "choice": match c.choice_local { Some(true) => "local", Some(false) => "remote", None => "unresolved" },
    })).collect();
    serde_json::to_string_pretty(&rows).unwrap_or_else(|_| "[]".into())
}
