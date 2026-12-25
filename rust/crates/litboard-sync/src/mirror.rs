//! 云端整理：预览、对象核验、条件写库与归档回执。

#[path = "mirror_archive.rs"]
mod archive;
use crate::SyncError;
use crate::assets_sync::{AssetSyncContext, sync_workspace_assets};
use crate::envelope::{create_sync_envelope, workspace_content_hash};
use crate::ledger_store::{AssetLedgerStore, remote_key};
pub use crate::mirror_types::{CleanupManifest, CleanupManifestObject, CloudMirrorPlan, MirrorApplyOptions, MirrorApplyResult, MirrorExtraObject};
pub use archive::restore_from_manifest;
use crate::sanitize::{collect_registered_cloud_names, safe_cloud_name, sanitize_cloud_assets};
use crate::webdav::{RemoteLibraryState, WebDavOptions, WebDavTransport, conditional_put, read_remote_library, verify_remote_library_write, walk_remote_assets};
use litboard_protocol::WorkspaceSnapshot;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// 判断规范的非空强 ETag。
pub fn is_strong_etag(etag: Option<&str>) -> bool {
    etag.is_some_and(|v| v.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b == 0x21 || (0x23..=0x7e).contains(&b) || b >= 0x80)))
}

/// 生成只读整理预览并绑定远端身份。
pub fn create_mirror_plan<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, local_workspace: &WorkspaceSnapshot, plan_id: impl Into<String>,
) -> Result<CloudMirrorPlan, SyncError> {
    let opts = fresh_options(opts);
    let baseline = read_remote_library(transport, &opts)?;
    if baseline.path_conflict || (baseline.exists && !is_strong_etag(baseline.etag.as_deref())) {
        return Err(SyncError::GuardBlocked("云端库缺少强 ETag 或路径冲突，不能安全整理".into()));
    }
    let inventory = strict_inventory(transport, &opts)?;
    let extras = archive::list_extras(transport, &opts, &inventory, local_workspace)?;
    let cleanup_supported = extras.iter().all(|e| is_strong_etag(Some(&e.etag)));
    let missing_assets = missing_assets(local_workspace, &inventory.keys().cloned().collect());
    let id = plan_id.into();
    if safe_cloud_name(&id).as_deref() != Some(&id) || id.contains('/') { return Err(SyncError::InvalidPayload("整理计划编号非法".into())); }
    assert_remote_unchanged(transport, &opts, &baseline)?;
    Ok(CloudMirrorPlan {
        archive_path: format!("backups/cleanup-{id}/"), plan_id: id,
        remote_key: remote_key(&opts), attachments_url: opts.attachments_url.clone(),
        local_signature: workspace_content_hash(local_workspace), baseline,
        workspace: local_workspace.clone(), extras, missing_assets, cleanup_supported,
    })
}

/// 核验并补传对象，提交真实登记后尝试归档。
pub fn apply_mirror_plan<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, plan: &CloudMirrorPlan, current_local: &WorkspaceSnapshot,
    apply_opts: MirrorApplyOptions, config_dir: &Path, ledger: &mut AssetLedgerStore,
) -> Result<MirrorApplyResult, SyncError> {
    validate_mirror_preconditions(opts, plan, current_local, apply_opts)?;
    let opts = fresh_options(opts);
    assert_remote_unchanged(transport, &opts, &plan.baseline)?;
    let mut inventory = strict_inventory(transport, &opts)?;
    if apply_opts.archive_extras { archive::assert_plan_extras(transport, &opts, plan, &inventory, current_local)?; }
    let mut local_workspace = current_local.clone();
    sync_mirror_assets(transport, &opts, plan, &mut local_workspace, config_dir, ledger, &mut inventory, apply_opts.now_ms)?;
    let archive_error = if apply_opts.archive_extras {
        archive::recheck_inventory(transport, &opts, plan, &local_workspace, ledger, &inventory)?
    } else { None };
    let verified_names = collect_registered_cloud_names(&local_workspace);
    let target = sanitize_cloud_assets(&local_workspace, &verified_names, Some(&BTreeSet::new()), None).workspace;
    assert_remote_unchanged(transport, &opts, &plan.baseline)?;
    let archive_requested = apply_opts.archive_extras && archive_error.is_none() && !plan.extras.is_empty();
    let written = commit_mirror_library(transport, &opts, plan, &target, config_dir, apply_opts.now_ms, archive_requested)?;
    let (moved, archive_error) = if archive_requested {
        archive::archive_verified(transport, &opts, plan, &written, &local_workspace, ledger, &inventory)
    } else { (0, archive_error) };
    Ok(MirrorApplyResult { complete: archive_error.is_none(), moved, pending_attachments: 0,
        archive_path: plan.archive_path.clone(), new_remote_etag: written.etag,
        local_workspace, cloud_workspace: written.envelope.to_workspace(), archive_error })
}

/// 禁止使用旧目标、无确认或过期的本机快照。
fn validate_mirror_preconditions(opts: &WebDavOptions, plan: &CloudMirrorPlan, current: &WorkspaceSnapshot, apply: MirrorApplyOptions) -> Result<(), SyncError> {
    if !apply.confirm_local_authoritative { return Err(SyncError::GuardBlocked("请先明确确认以本机文献库为准".into())); }
    if apply.archive_extras && !plan.cleanup_supported { return Err(SyncError::GuardBlocked("多余文件缺少强 ETag，不允许启用归档".into())); }
    if remote_key(opts) != plan.remote_key || opts.attachments_url != plan.attachments_url {
        return Err(SyncError::RemoteChanged("云端账号或目录已变化，请重新预览".into()));
    }
    if current != &plan.workspace || workspace_content_hash(current) != plan.local_signature {
        return Err(SyncError::LocalStale("本机文献库已变化，请重新预览整理计划".into()));
    }
    Ok(())
}

/// 采用同源凭证核实所有活动资产。
#[allow(clippy::too_many_arguments)]
fn sync_mirror_assets<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, plan: &CloudMirrorPlan,
    workspace: &mut WorkspaceSnapshot, config_dir: &Path, ledger: &mut AssetLedgerStore,
    inventory: &mut BTreeMap<String, String>, now_ms: i64) -> Result<(), SyncError> {
    let remote_workspace = plan.baseline.envelope.to_workspace();
    let mut created = BTreeSet::new();
    let mut ctx = AssetSyncContext {
        opts, config_dir, known_remote: inventory, remote_workspace: Some(&remote_workspace),
        ledger, created_dirs: &mut created, now_ms: now_ms.max(0) as u64,
        ledger_dirty: 0, pacer_state: None, on_progress: None,
    };
    let report = sync_workspace_assets(transport, workspace, &mut ctx)?;
    if let Some(failure) = report.failures.first() {
        return Err(SyncError::GuardBlocked(format!("附件核验失败（{} 项）：{}；已保留原库，请重新预览", report.failures.len(), failure.message)));
    }
    let missing = missing_assets(workspace, &report.verified_names);
    if !missing.is_empty() {
        return Err(SyncError::GuardBlocked(format!("仍有 {} 项附件待补齐（{}），已保留原库", missing.len(), missing[0])));
    }
    Ok(())
}

/// 收集缺失或尚未登记的活动附件。
fn missing_assets(ws: &WorkspaceSnapshot, verified: &BTreeSet<String>) -> Vec<String> {
    let paper_assets = ws.papers.iter().filter(|p| p.deleted_at.is_none()).flat_map(|p| {
        p.attachments.iter().map(|a| (a.cloud_name.as_str(), a.file_name.as_str()))
            .chain(p.pdf_annotations.iter().filter(|a| a.kind == "snapshot").map(|a| (a.cloud_name.as_deref().unwrap_or(""), a.id.as_str())))
    });
    let note_assets = ws.notes.iter().filter(|n| n.deleted_at.is_none())
        .flat_map(|n| n.assets.iter().flatten().map(|a| (a.cloud_name.as_str(), a.file_name.as_str())));
    paper_assets.chain(note_assets).filter(|(name, _)| safe_cloud_name(name).is_none_or(|n| !verified.contains(&n)))
        .map(|(name, label)| if name.is_empty() { label.to_owned() } else { name.to_owned() }).collect()
}

/// 备份并提交变化后的云端库。
fn commit_mirror_library<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, plan: &CloudMirrorPlan,
    workspace: &WorkspaceSnapshot, config_dir: &Path, now_ms: i64, archive: bool) -> Result<RemoteLibraryState, SyncError> {
    let envelope = create_sync_envelope(workspace);
    let unchanged = plan.baseline.exists && same_envelope(&envelope, &plan.baseline.envelope);
    if unchanged && !archive { assert_remote_unchanged(transport, opts, &plan.baseline)?; return Ok(plan.baseline.clone()); }
    archive::write_and_verify_manifest(transport, opts, plan, now_ms)?;
    if unchanged { assert_remote_unchanged(transport, opts, &plan.baseline)?; return Ok(plan.baseline.clone()); }
    if plan.baseline.exists {
        crate::webdav::backup_cloud_library(transport, opts, &plan.baseline, &config_dir.join("sync-history"), &format!("{now_ms:016}"))?;
    }
    let body = serde_json::to_vec(&envelope).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    conditional_put(transport, &opts.file_url, body, &opts.headers, plan.baseline.etag.as_deref(), !plan.baseline.exists)?;
    let written = verify_remote_library_write(transport, opts, workspace)?;
    if !same_envelope(&written.envelope, &envelope) {
        return Err(SyncError::RemoteChanged("写库后的版本或阅读时间已变化，停止整理".into()));
    }
    Ok(written)
}

/// 忽略传输顺序，比较版本与全部内容。
fn same_envelope(left: &crate::envelope::SyncEnvelope, right: &crate::envelope::SyncEnvelope) -> bool {
    let reads = |envelope: &crate::envelope::SyncEnvelope| envelope.papers.iter()
        .map(|p| (p.id.as_str().to_owned(), p.last_read_at)).collect::<BTreeMap<_, _>>();
    left.sync_version == right.sync_version
        && workspace_content_hash(&left.to_workspace()) == workspace_content_hash(&right.to_workspace())
        && reads(left) == reads(right)
}

/// 整理始终使用无缓存的完整目录清单。
fn strict_inventory<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions) -> Result<BTreeMap<String, String>, SyncError> {
    walk_remote_assets(transport, opts, true, None)?
        .ok_or_else(|| SyncError::GuardBlocked("云端清单不可完整核验，已停止整理".into()))
}

/// 禁止使用服务端缓存版本。
fn fresh_options(opts: &WebDavOptions) -> WebDavOptions {
    let mut opts = opts.clone();
    opts.headers.insert("Cache-Control".into(), "no-cache".into());
    opts
}

/// 复核远端库完整内容与强版本。
fn assert_remote_unchanged<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, expected: &RemoteLibraryState) -> Result<(), SyncError> {
    let current = read_remote_library(transport, opts)?;
    if current.exists != expected.exists || current.path_conflict || current.etag != expected.etag || current.envelope != expected.envelope {
        return Err(SyncError::RemoteChanged("云端库已发生变化，已中止整理".into()));
    }
    Ok(())
}
