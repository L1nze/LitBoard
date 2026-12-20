//! `litboard-sync` 云同步、字段级冲突对照、云端整理与冲突导出执行器。

pub use crate::webdav_client::WebDavClient;

use crate::app_settings::AppSettings;
use crate::cred_vault::CRED_WEBDAV_PASS;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use litboard_model::WorkspaceSnapshot;
use litboard_platform::CredentialStore;
use litboard_sync::{
    AppliedSyncPlan, CloudMirrorPlan, ConflictChoice, MirrorApplyOptions, MirrorApplyResult,
    PacingProfile, PinMap, SyncConflict, SyncMode, SyncPlan, SyncPlanInput, WebDavOptions,
    WebDavTransport, apply_mirror_plan, apply_sync_plan, conditional_put, create_mirror_plan,
    create_sync_plan, read_remote_library, walk_remote_assets,
};
use litboard_ui::{SyncConflictItemView, SyncDialogMode, SyncDialogsState};
use std::collections::BTreeMap;

/// 根据当前设置与独立凭据库组装 `WebDavOptions`。
pub fn build_webdav_options(cfg: &AppSettings, creds: &dyn CredentialStore) -> Result<WebDavOptions, String> {
    let base = cfg.webdav_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("请先填写 WebDAV 地址".into());
    }
    let user = cfg.webdav_user.trim();
    let pass = creds.get(CRED_WEBDAV_PASS).map_err(|e| e.to_string())?.unwrap_or_default();
    if user.is_empty() || pass.is_empty() {
        return Err("请先填写 WebDAV 账号与应用密码".into());
    }
    let folder = cfg.webdav_folder.trim().trim_matches('/');
    let folder_url = if folder.is_empty() { base.to_owned() } else { format!("{base}/{folder}") };
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".into(), format!("Basic {}", B64.encode(format!("{user}:{pass}"))));
    let pacing = match cfg.webdav_pacing.as_str() {
        "pro" => PacingProfile::Pro,
        "unlimited" => PacingProfile::Unlimited,
        _ => PacingProfile::Free,
    };
    Ok(WebDavOptions {
        file_url: format!("{folder_url}/litboard-library.json"),
        attachments_url: format!("{folder_url}/attachments"),
        folder_url,
        headers,
        pacing,
    })
}

/// 执行 WebDAV 登录测试（只读读取远端库状态）。
pub fn test_webdav_login<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions) -> Result<String, String> {
    let state = read_remote_library(transport, opts).map_err(|e| e.to_string())?;
    if state.exists {
        Ok(format!("登录成功：云端已有 {} 篇文献", state.envelope.papers.len()))
    } else {
        Ok("登录成功：云端目录可访问（尚无远端库文件）".into())
    }
}

/// 只读检查云端文献与附件概览。
pub fn inspect_remote_summary<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions) -> Result<String, String> {
    let state = read_remote_library(transport, opts).map_err(|e| e.to_string())?;
    let assets = walk_remote_assets(transport, opts, false, None).map_err(|e| e.to_string())?;
    let asset_label = assets.map_or_else(|| "不支持列举".into(), |m| format!("{} 个", m.len()));
    Ok(format!(
        "云端：{} 篇文献 / {} 条笔记 / 附件 {}（ETag: {}）",
        state.envelope.papers.len(),
        state.envelope.notes.len(),
        asset_label,
        state.etag.as_deref().unwrap_or("无")
    ))
}

/// 从远端构建双向合并或云端恢复计划。
pub fn build_sync_plan_from_remote<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    base: Option<WorkspaceSnapshot>,
    local: WorkspaceSnapshot,
    pins: PinMap,
    mode: SyncMode,
    now: i64,
) -> Result<SyncPlan, String> {
    let remote = read_remote_library(transport, opts).map_err(|e| e.to_string())?;
    let input = SyncPlanInput {
        base,
        local,
        remote: remote.envelope.to_workspace(),
        mode,
        now,
        remote_etag: remote.etag,
        pins,
    };
    Ok(create_sync_plan(&input))
}

/// 将 `SyncPlan` 填充到 UI 对照弹窗状态。
pub fn populate_plan_dialog(plan: &SyncPlan, mode: SyncDialogMode, dialogs: &mut SyncDialogsState) {
    dialogs.mode = mode;
    dialogs.title = match mode {
        SyncDialogMode::Restore => "从云端恢复对照".into(),
        SyncDialogMode::Merge => "本机与云端同步对照".into(),
        SyncDialogMode::Mirror => "以本机为准整理云端".into(),
    };
    dialogs.summary = format!(
        "共比对 {} 条实体，发现 {} 项字段/实体冲突。",
        plan.entities.len(),
        plan.conflicts.len()
    );
    dialogs.conflicts = plan.conflicts.iter().map(conflict_to_view).collect();
    dialogs.bulk_delete_warning = plan.bulk_delete_guard.triggered.then(|| {
        format!(
            "批量删除保护：云端有效文献将减少 {} 篇（阈值 {}），请核对后再确认。",
            plan.bulk_delete_guard.removed_count, plan.bulk_delete_guard.threshold
        )
    });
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
        plan.baseline.envelope.papers.len(),
        plan.extras.len(),
        plan.missing_assets.len()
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

/// 将用户决议应用于 `SyncPlan` 并条件写回 WebDAV。
pub fn apply_resolved_sync_plan<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    plan: &SyncPlan,
    choices: &BTreeMap<String, ConflictChoice>,
    allow_bulk_delete: bool,
) -> Result<AppliedSyncPlan, String> {
    let applied = apply_sync_plan(plan, choices, allow_bulk_delete).map_err(|e| e.to_string())?;
    let payload = serde_json::to_vec(&applied.envelope).map_err(|e| e.to_string())?;
    conditional_put(
        transport,
        &opts.file_url,
        payload,
        &opts.headers,
        plan.remote_etag.as_deref(),
        plan.remote_etag.is_none(),
    )
    .map_err(|e| e.to_string())?;
    Ok(applied)
}

/// 生成云端整理预览计划。
pub fn build_mirror_plan_from_remote<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    local: &WorkspaceSnapshot,
    plan_id: &str,
) -> Result<CloudMirrorPlan, String> {
    create_mirror_plan(transport, opts, local, plan_id).map_err(|e| e.to_string())
}

/// 执行云端整理计划（强制要求勾选确认）。
pub fn execute_mirror_plan<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    plan: &CloudMirrorPlan,
    local: &WorkspaceSnapshot,
    confirm: bool,
    archive_extras: bool,
    now_ms: i64,
) -> Result<MirrorApplyResult, String> {
    let apply_opts = MirrorApplyOptions {
        confirm_local_authoritative: confirm,
        archive_extras,
        now_ms,
    };
    apply_mirror_plan(transport, opts, plan, local, apply_opts).map_err(|e| e.to_string())
}

/// 将单条同步冲突转为 UI 对照行。
fn conflict_to_view(c: &SyncConflict) -> SyncConflictItemView {
    SyncConflictItemView {
        conflict_id: c.conflict_id.clone(),
        collection: c.collection.as_str().to_owned(),
        entity_id: c.entity_id.clone(),
        field: c.field.clone().unwrap_or_else(|| "整条记录".into()),
        local_preview: summarize_json(c.local.as_ref()),
        remote_preview: summarize_json(c.remote.as_ref()),
        choice_local: None,
    }
}

/// 将 JSON 冲突值格式化为单行简短预览文本。
fn summarize_json(v: Option<&serde_json::Value>) -> String {
    let Some(val) = v else { return "(已删除 / 无)".into() };
    let text = match val {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}

/// 将冲突项列表导出为美化 JSON 文本。
pub fn export_conflicts_json(items: &[SyncConflictItemView]) -> String {
    let rows: Vec<serde_json::Value> = items.iter().map(|c| serde_json::json!({
        "conflictId": c.conflict_id,
        "collection": c.collection,
        "entityId": c.entity_id,
        "field": c.field,
        "local": c.local_preview,
        "remote": c.remote_preview,
        "choice": match c.choice_local { Some(true) => "local", Some(false) => "remote", None => "unresolved" },
    })).collect();
    serde_json::to_string_pretty(&rows).unwrap_or_else(|_| "[]".into())
}
