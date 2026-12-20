//! 以本机为准整理云端：只读预览、cleanup manifest 写读校验、归档 MOVE 与并发中断恢复。

use crate::SyncError;
use crate::envelope::{create_sync_envelope, workspace_content_hash};
pub use crate::mirror_types::{
    CleanupManifest, CleanupManifestObject, CloudMirrorPlan, MirrorApplyOptions,
    MirrorApplyResult, MirrorExtraObject,
};
use crate::sanitize::{collect_registered_cloud_names, sanitize_cloud_assets};
use crate::webdav::{
    RemoteLibraryState, WebDavMethod, WebDavOptions, WebDavRequest, WebDavTransport,
    check_rate_limit, conditional_put, ensure_remote_dir, join_url, read_remote_library,
    walk_remote_assets,
};
use litboard_protocol::WorkspaceSnapshot;
use std::collections::BTreeSet;

/// 判断 ETag 是否为非空强 ETag（拒绝弱 ETag `W/`）。
pub fn is_strong_etag(etag: Option<&str>) -> bool {
    etag.map(str::trim)
        .is_some_and(|v| !v.is_empty() && !v.starts_with("W/") && !v.starts_with("w/"))
}

/// 忽略引号比较两个 ETag 是否等价。
fn same_etag(left: &str, right: &str) -> bool {
    left == right || left.replace('"', "") == right.replace('"', "")
}

/// 生成「以本机为准整理云端」的只读预览计划；清单不可完整核验时返回错误。
pub fn create_mirror_plan<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    local_workspace: &WorkspaceSnapshot,
    plan_id: impl Into<String>,
) -> Result<CloudMirrorPlan, SyncError> {
    let baseline = read_remote_library(transport, opts)?;
    if baseline.exists && !is_strong_etag(baseline.etag.as_deref()) {
        return Err(SyncError::GuardBlocked("云端库缺少强 ETag，不能安全整理".into()));
    }
    let Some(inventory) = walk_remote_assets(transport, opts, true, None)? else {
        return Err(SyncError::GuardBlocked("无法完整核验云端文件清单，拒绝生成整理计划".into()));
    };
    let active_names = collect_registered_cloud_names(local_workspace);
    let extras: Vec<MirrorExtraObject> = inventory
        .iter()
        .filter(|(name, _)| !active_names.contains(*name))
        .map(|(name, etag)| MirrorExtraObject { name: name.clone(), etag: etag.clone() })
        .collect();
    let missing_assets: Vec<String> = active_names
        .iter()
        .filter(|name| !inventory.contains_key(*name))
        .cloned()
        .collect();
    let cleanup_supported = extras.iter().all(|e| is_strong_etag(Some(&e.etag)));
    let id = plan_id.into();
    Ok(CloudMirrorPlan {
        archive_path: format!("backups/cleanup-{id}/"),
        plan_id: id,
        local_signature: workspace_content_hash(local_workspace),
        baseline,
        workspace: local_workspace.clone(),
        extras,
        missing_assets,
        cleanup_supported,
    })
}

/// 执行云端整理计划：复核签名/ETag、写读 manifest、条件写库、可选 MOVE 归档与并发中断回退。
pub fn apply_mirror_plan<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    plan: &CloudMirrorPlan,
    current_local: &WorkspaceSnapshot,
    apply_opts: MirrorApplyOptions,
) -> Result<MirrorApplyResult, SyncError> {
    validate_mirror_preconditions(plan, current_local, apply_opts)?;
    assert_remote_unchanged(transport, opts, &plan.baseline)?;
    if apply_opts.archive_extras && !plan.missing_assets.is_empty() {
        return Err(SyncError::GuardBlocked("启用归档前须先补齐全部活动附件".into()));
    }
    write_and_verify_manifest(transport, opts, plan, apply_opts.now_ms)?;
    let inventory = walk_remote_assets(transport, opts, true, None)?
        .ok_or_else(|| SyncError::GuardBlocked("云端清单不可用，已停止整理".into()))?;
    let remote_set: BTreeSet<String> = inventory.keys().cloned().collect();
    let target_ws = if apply_opts.archive_extras {
        plan.workspace.clone()
    } else {
        sanitize_cloud_assets(&plan.workspace, &BTreeSet::new(), Some(&remote_set), None).workspace
    };
    let written = write_mirror_library(transport, opts, &target_ws, &plan.baseline)?;
    let moved = if apply_opts.archive_extras {
        archive_extra_objects(transport, opts, plan, &written)?
    } else {
        0
    };
    Ok(MirrorApplyResult {
        complete: true,
        moved,
        pending_attachments: plan.missing_assets.len(),
        archive_path: plan.archive_path.clone(),
        new_remote_etag: written.etag,
    })
}

/// 校验用户确认、强 ETag 门禁与本机签名。
fn validate_mirror_preconditions(
    plan: &CloudMirrorPlan,
    current_local: &WorkspaceSnapshot,
    apply_opts: MirrorApplyOptions,
) -> Result<(), SyncError> {
    if !apply_opts.confirm_local_authoritative {
        return Err(SyncError::GuardBlocked("请先明确确认以本机文献库为准".into()));
    }
    if apply_opts.archive_extras && !plan.cleanup_supported {
        return Err(SyncError::GuardBlocked("多余文件缺少强 ETag，不允许启用归档".into()));
    }
    if workspace_content_hash(current_local) != plan.local_signature {
        return Err(SyncError::LocalStale("本机文献库已变化，请重新预览整理计划".into()));
    }
    Ok(())
}

/// 写入并回读校验 `backups/cleanup-<planId>/manifest.json`。
fn write_and_verify_manifest<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    plan: &CloudMirrorPlan,
    now_ms: i64,
) -> Result<(), SyncError> {
    let backups_url = join_url(&opts.folder_url, "backups");
    let _ = ensure_remote_dir(transport, &backups_url, &opts.headers)?;
    let archive_url = join_url(&opts.folder_url, plan.archive_path.trim_end_matches('/'));
    let _ = ensure_remote_dir(transport, &archive_url, &opts.headers)?;
    let manifest = CleanupManifest {
        version: 1,
        created_at: now_ms,
        library: plan.baseline.envelope.clone(),
        objects: plan.extras.iter().enumerate().map(|(i, e)| CleanupManifestObject {
            source: e.name.clone(), etag: e.etag.clone(), archived: format!("{i}.asset"),
        }).collect(),
    };
    let payload = serde_json::to_vec(&manifest).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let manifest_url = join_url(&archive_url, "manifest.json");
    conditional_put(transport, &manifest_url, payload.clone(), &opts.headers, None, true)?;
    let verify = transport.execute(WebDavRequest {
        method: WebDavMethod::Get, url: manifest_url, headers: opts.headers.clone(), body: Vec::new(),
    })?;
    check_rate_limit(&verify, None, 0)?;
    if !verify.is_success() || verify.body != payload {
        return Err(SyncError::GuardBlocked("整理 manifest 回读校验失败，已中止".into()));
    }
    Ok(())
}

/// 条件写整理后的远端库并回读新基线。
fn write_mirror_library<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    workspace: &WorkspaceSnapshot,
    baseline: &RemoteLibraryState,
) -> Result<RemoteLibraryState, SyncError> {
    let body = serde_json::to_vec(&create_sync_envelope(workspace))
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    conditional_put(transport, &opts.file_url, body, &opts.headers, baseline.etag.as_deref(), !baseline.exists)?;
    read_remote_library(transport, opts)
}

/// 逐项 MOVE 多余对象至归档目录；若每步复核检测到并发改动则尝试移回且不覆盖新对象。
fn archive_extra_objects<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    plan: &CloudMirrorPlan,
    expected_remote: &RemoteLibraryState,
) -> Result<usize, SyncError> {
    let archive_url = join_url(&opts.folder_url, plan.archive_path.trim_end_matches('/'));
    let mut moved = 0;
    for (idx, extra) in plan.extras.iter().enumerate() {
        assert_remote_unchanged(transport, opts, expected_remote)?;
        let src_url = join_url(&opts.attachments_url, &extra.name);
        let dst_url = join_url(&archive_url, &format!("{idx}.asset"));
        move_object(transport, opts, &src_url, &dst_url, Some(&extra.etag))?;
        moved += 1;
        if let Err(err) = assert_remote_unchanged(transport, opts, expected_remote) {
            let _ = move_object(transport, opts, &dst_url, &src_url, None);
            return Err(err);
        }
    }
    Ok(moved)
}

/// 按 `manifest.json` 映射将已归档对象安全移回原路径（带 `Overwrite: F`，不覆盖新上传对象）。
pub fn restore_from_manifest<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    archive_path: &str,
    manifest: &CleanupManifest,
) -> Result<usize, SyncError> {
    let archive_url = join_url(&opts.folder_url, archive_path.trim_end_matches('/'));
    let mut restored = 0;
    for obj in &manifest.objects {
        let (Some(archived), Some(source)) = (
            crate::sanitize::safe_cloud_name(&obj.archived),
            crate::sanitize::safe_cloud_name(&obj.source),
        ) else {
            continue;
        };
        let src_url = join_url(&archive_url, &archived);
        let dst_url = join_url(&opts.attachments_url, &source);
        if move_object(transport, opts, &src_url, &dst_url, None).is_ok() {
            restored += 1;
        }
    }
    Ok(restored)
}

/// 执行带 `Overwrite: F` 和可选 `If-Match` 的 WebDAV MOVE。
fn move_object<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    src_url: &str,
    dst_url: &str,
    if_match: Option<&str>,
) -> Result<(), SyncError> {
    let mut headers = opts.headers.clone();
    headers.insert("Destination".into(), dst_url.to_owned());
    headers.insert("Overwrite".into(), "F".into());
    if let Some(etag) = if_match {
        headers.insert("If-Match".into(), etag.to_owned());
    }
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Move,
        url: src_url.to_owned(),
        headers,
        body: Vec::new(),
    })?;
    check_rate_limit(&resp, None, 0)?;
    if !resp.is_success() {
        return Err(SyncError::Transport(format!("MOVE 失败（HTTP {}）", resp.status)));
    }
    Ok(())
}

/// 复核远端库状态、ETag 与哈希是否仍与预期一致。
fn assert_remote_unchanged<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    expected: &RemoteLibraryState,
) -> Result<(), SyncError> {
    let current = read_remote_library(transport, opts)?;
    let etag_ok = match (current.etag.as_deref(), expected.etag.as_deref()) {
        (Some(a), Some(b)) => same_etag(a, b),
        (None, None) => true,
        _ => false,
    };
    if current.exists != expected.exists || !etag_ok || current.remote_hash != expected.remote_hash {
        return Err(SyncError::RemoteChanged("云端库已发生变化，已中止整理".into()));
    }
    Ok(())
}
