//! 整理清单备份、实时版本复核与可恢复 MOVE。

use super::*;
use crate::assets_sync::download_and_verify;
use crate::webdav::{WebDavMethod, WebDavRequest, check_rate_limit, ensure_remote_dir, join_url};

/// 列出多余对象并补充缺失的强版本。
pub(super) fn list_extras<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions,
    inventory: &BTreeMap<String, String>, workspace: &WorkspaceSnapshot) -> Result<Vec<MirrorExtraObject>, SyncError> {
    let active = collect_registered_cloud_names(workspace);
    let mut extras = Vec::new();
    for (name, etag) in inventory.iter().filter(|(name, _)| !active.contains(*name)) {
        let etag = if is_strong_etag(Some(etag)) { etag.clone() } else { head_version(transport, opts, name)?.unwrap_or_default() };
        extras.push(MirrorExtraObject { name: name.clone(), etag });
    }
    Ok(extras)
}

/// 校验实时多余对象与用户预览一致。
pub(super) fn assert_plan_extras<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions,
    plan: &CloudMirrorPlan, inventory: &BTreeMap<String, String>, workspace: &WorkspaceSnapshot) -> Result<(), SyncError> {
    if list_extras(transport, opts, inventory, workspace)? != plan.extras {
        return Err(SyncError::RemoteChanged("多余附件清单或版本已变化，请重新预览".into()));
    }
    Ok(())
}

/// 核实补传后的活动对象与归档计划。
pub(super) fn recheck_inventory<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions,
    plan: &CloudMirrorPlan, workspace: &WorkspaceSnapshot, ledger: &AssetLedgerStore,
    verified: &BTreeMap<String, String>) -> Result<Option<SyncError>, SyncError> {
    let live = strict_inventory(transport, opts)?;
    verify_live_assets(transport, opts, workspace, ledger, verified, &live)?;
    match assert_plan_extras(transport, opts, plan, &live, workspace) {
        Ok(()) => Ok(None),
        Err(e @ SyncError::RemoteChanged(_)) => Ok(Some(e)),
        Err(e) => Err(e),
    }
}

/// 活动对象版本变化时重新核对摘要。
fn verify_live_assets<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, workspace: &WorkspaceSnapshot,
    ledger: &AssetLedgerStore, verified: &BTreeMap<String, String>, live: &BTreeMap<String, String>) -> Result<(), SyncError> {
    for name in collect_registered_cloud_names(workspace) {
        let version = live.get(&name).ok_or_else(|| SyncError::RemoteChanged(format!("活动附件已消失：{name}")))?;
        if let Some(norm) = crate::assets_sync::normalize_strong_etag(version)
            && verified.get(&name).and_then(|v| crate::assets_sync::normalize_strong_etag(v)) == Some(norm)
        { continue; }
        let proof = ledger.folders.get(opts.folder_url.trim().trim_end_matches('/'))
            .and_then(|bucket| bucket.objects.get(&name))
            .ok_or_else(|| SyncError::GuardBlocked(format!("活动附件缺少内容凭证：{name}")))?;
        download_and_verify(transport, opts, &name, &proof.hash, Some(proof.size), false)?;
    }
    Ok(())
}

/// 条件创建 manifest 并无缓存回读旧库。
pub(super) fn write_and_verify_manifest<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions,
    plan: &CloudMirrorPlan, now_ms: i64) -> Result<(), SyncError> {
    let backups_url = join_url(&opts.folder_url, "backups");
    let archive_url = join_url(&opts.folder_url, plan.archive_path.trim_end_matches('/'));
    if !ensure_remote_dir(transport, &backups_url, &opts.headers)? || !ensure_remote_dir(transport, &archive_url, &opts.headers)? {
        return Err(SyncError::GuardBlocked("无法创建整理备份目录".into()));
    }
    let manifest = CleanupManifest { version: 1, created_at: now_ms, library: plan.baseline.envelope.clone(),
        objects: plan.extras.iter().enumerate().map(|(i, e)| CleanupManifestObject {
            source: e.name.clone(), etag: e.etag.clone(), archived: format!("{i}.asset"),
        }).collect() };
    let payload = serde_json::to_vec(&manifest).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let manifest_url = join_url(&archive_url, "manifest.json");
    conditional_put(transport, &manifest_url, payload.clone(), &opts.headers, None, true)?;
    let verify = transport.execute(WebDavRequest { method: WebDavMethod::Get, url: manifest_url, headers: opts.headers.clone(), body: Vec::new() })?;
    check_rate_limit(&verify, None, 0)?;
    if verify.status != 200 || verify.body != payload {
        return Err(SyncError::GuardBlocked("整理 manifest 回读校验失败，已中止".into()));
    }
    Ok(())
}

/// 写库后再次核查实时清单再归档。
pub(super) fn archive_verified<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions,
    plan: &CloudMirrorPlan, written: &RemoteLibraryState, workspace: &WorkspaceSnapshot,
    ledger: &AssetLedgerStore, verified: &BTreeMap<String, String>) -> (usize, Option<SyncError>) {
    match recheck_inventory(transport, opts, plan, workspace, ledger, verified) {
        Ok(None) => archive_extra_objects(transport, opts, plan, written),
        Ok(Some(err)) | Err(err) => (0, Some(err)),
    }
}

/// 逐项归档，出现异常尽力恢复已移动对象。
fn archive_extra_objects<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions,
    plan: &CloudMirrorPlan, written: &RemoteLibraryState) -> (usize, Option<SyncError>) {
    if !is_strong_etag(written.etag.as_deref()) {
        return (0, Some(SyncError::GuardBlocked("写入后的云端库缺少强 ETag，已停止归档".into())));
    }
    let mut moved = 0;
    let result = (|| {
        for (index, extra) in plan.extras.iter().enumerate() {
            assert_remote_unchanged(transport, opts, written)?;
            assert_extra_version(transport, opts, extra)?;
            let (src, dst) = archive_urls(opts, plan, index, extra);
            move_object(transport, opts, &src, &dst, Some(&extra.etag))?;
            moved += 1;
            assert_remote_unchanged(transport, opts, written)?;
        }
        Ok(())
    })();
    if let Err(err) = result {
        let remaining = rollback_moves(transport, opts, plan, moved);
        return (remaining, Some(err));
    }
    (moved, None)
}

/// 计算已确认对象的归档源和目标。
fn archive_urls(opts: &WebDavOptions, plan: &CloudMirrorPlan, index: usize, extra: &MirrorExtraObject) -> (String, String) {
    let archive = join_url(&opts.folder_url, plan.archive_path.trim_end_matches('/'));
    (join_url(&opts.attachments_url, &extra.name), join_url(&archive, &format!("{index}.asset")))
}

/// 逐项复核强版本，HEAD 无版本时重列。
fn assert_extra_version<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, extra: &MirrorExtraObject) -> Result<(), SyncError> {
    let actual = match head_version(transport, opts, &extra.name)? {
        Some(etag) => Some(etag),
        None => strict_inventory(transport, opts)?.remove(&extra.name),
    };
    if actual.as_deref() != Some(&extra.etag) || !is_strong_etag(actual.as_deref()) {
        return Err(SyncError::RemoteChanged(format!("多余附件已变化：{}，请重新预览", extra.name)));
    }
    Ok(())
}

/// HEAD 仅信任成功响应中的强版本。
fn head_version<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, name: &str) -> Result<Option<String>, SyncError> {
    let resp = transport.execute(WebDavRequest { method: WebDavMethod::Head, url: join_url(&opts.attachments_url, name), headers: opts.headers.clone(), body: Vec::new() })?;
    check_rate_limit(&resp, None, 0)?;
    if matches!(resp.status, 403 | 405 | 501) { return Ok(None); }
    if !matches!(resp.status, 200 | 204) { return Err(SyncError::RemoteChanged(format!("无法确认附件 {name}（HTTP {}）", resp.status))); }
    Ok(resp.header("etag").filter(|v| is_strong_etag(Some(v))).map(str::to_owned))
}

/// 恢复已移动对象，绝不覆盖新上传文件。
fn rollback_moves<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, plan: &CloudMirrorPlan, moved: usize) -> usize {
    let mut remaining = moved;
    for (index, extra) in plan.extras.iter().enumerate().take(moved).rev() {
        let (src, dst) = archive_urls(opts, plan, index, extra);
        if move_object(transport, opts, &dst, &src, None).is_ok() { remaining -= 1; }
    }
    remaining
}

/// 从 manifest 安全移回归档对象。
pub fn restore_from_manifest<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions,
    archive_path: &str, manifest: &CleanupManifest) -> Result<usize, SyncError> {
    let archive_url = join_url(&opts.folder_url, archive_path.trim_end_matches('/'));
    let mut restored = 0;
    for obj in &manifest.objects {
        let (Some(archived), Some(source)) = (safe_cloud_name(&obj.archived), safe_cloud_name(&obj.source)) else { continue; };
        let src = join_url(&archive_url, &archived);
        let dst = join_url(&opts.attachments_url, &source);
        if move_object(transport, opts, &src, &dst, None).is_ok() { restored += 1; }
    }
    Ok(restored)
}

/// 发送不覆盖目标的条件 MOVE。
fn move_object<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, src: &str, dst: &str, if_match: Option<&str>) -> Result<(), SyncError> {
    let mut headers = opts.headers.clone();
    headers.insert("Destination".into(), dst.to_owned());
    headers.insert("Overwrite".into(), "F".into());
    if let Some(etag) = if_match { headers.insert("If-Match".into(), etag.to_owned()); }
    let resp = transport.execute(WebDavRequest { method: WebDavMethod::Move, url: src.to_owned(), headers, body: Vec::new() })?;
    check_rate_limit(&resp, None, 0)?;
    if !matches!(resp.status, 200 | 201 | 204) { return Err(SyncError::Transport(format!("MOVE 失败（HTTP {}）", resp.status))); }
    Ok(())
}
