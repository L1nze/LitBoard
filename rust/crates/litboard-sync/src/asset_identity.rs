//! 附件来源核对及云端保留项的内容核验。

use super::*;
use crate::pins::PinMap;

/// 确认无摘要附件来自当前云端题录。
pub(crate) fn legacy_attachment(ctx: &AssetSyncContext<'_>, pid: &str, aid: &str, name: &str) -> bool {
    ctx.remote_workspace.and_then(|ws| ws.papers.iter().find(|p| p.id.as_str() == pid && p.deleted_at.is_none()))
        .is_some_and(|p| p.attachments.iter().any(|a| a.id.as_str() == aid && a.cloud_name == name
            && a.cloud_hash.as_deref().unwrap_or_default().is_empty()))
}

/// 确认无摘要截图来自当前云端题录。
pub(super) fn legacy_annotation(ctx: &AssetSyncContext<'_>, pid: &str, aid: &str, name: &str) -> bool {
    ctx.remote_workspace.and_then(|ws| ws.papers.iter().find(|p| p.id.as_str() == pid && p.deleted_at.is_none()))
        .is_some_and(|p| p.pdf_annotations.iter().any(|a| a.kind == "snapshot" && a.id == aid
            && a.cloud_name.as_deref() == Some(name) && a.cloud_hash.as_deref().unwrap_or_default().is_empty()))
}

/// 确认无摘要笔记文件来自当前云端题录。
pub(super) fn legacy_note(ctx: &AssetSyncContext<'_>, id: &str, name: &str) -> bool {
    ctx.remote_workspace.and_then(|ws| ws.notes.iter().find(|n| n.id == id && n.deleted_at.is_none()))
        .is_some_and(|n| n.assets.iter().flatten().any(|a| a.cloud_name == name && a.cloud_hash.is_empty()))
}

/// 核对保留表替换后的云端附件内容。
pub(crate) fn verify_pinned_assets<T: WebDavTransport>(transport: &mut T, ws: &WorkspaceSnapshot,
    pins: &PinMap, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport) -> Result<(), SyncError> {
    for paper in ws.papers.iter().filter(|p| p.deleted_at.is_none() && pins.contains_key(&format!("papers:{}", p.id.as_str()))) {
        verify_pinned_paper(transport, paper, ctx, report)?;
    }
    for note in ws.notes.iter().filter(|n| n.deleted_at.is_none() && pins.contains_key(&format!("notes:{}", n.id))) {
        for asset in note.assets.iter().flatten() {
            let legacy = legacy_note(ctx, &note.id, &asset.cloud_name);
            verify_ref(transport, ctx, report, &asset.cloud_name, &asset.cloud_hash, asset.cloud_size, legacy)?;
        }
    }
    Ok(())
}

/// 核对保留文献的附件与截图。
fn verify_pinned_paper<T: WebDavTransport>(transport: &mut T, paper: &PaperSnapshot,
    ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport) -> Result<(), SyncError> {
    for asset in &paper.attachments {
        let legacy = legacy_attachment(ctx, paper.id.as_str(), asset.id.as_str(), &asset.cloud_name);
        verify_ref(transport, ctx, report, &asset.cloud_name, asset.cloud_hash.as_deref().unwrap_or_default(), asset.cloud_size.flatten(), legacy)?;
    }
    for ann in paper.pdf_annotations.iter().filter(|a| a.kind == "snapshot") {
        let name = ann.cloud_name.as_deref().unwrap_or_default();
        let legacy = legacy_annotation(ctx, paper.id.as_str(), &ann.id, name);
        verify_ref(transport, ctx, report, name, ann.cloud_hash.as_deref().unwrap_or_default(), ann.cloud_size.flatten(), legacy)?;
    }
    Ok(())
}

/// 核对单条保留登记，失败则中止提交。
fn verify_ref<T: WebDavTransport>(transport: &mut T, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
    name: &str, hash: &str, size: Option<i64>, legacy: bool) -> Result<(), SyncError> {
    if name.is_empty() { return Ok(()); }
    let name = safe_cloud_name(name).ok_or_else(|| SyncError::InvalidPayload("保留项云端对象名非法".into()))?;
    if ctx.skip_verified.is_some_and(|s| s.contains(&name)) {
        report.verified_names.insert(name);
        return Ok(());
    }
    let size = size.and_then(|v| u64::try_from(v).ok());
    if !version_proven(ctx, &name, hash, size) {
        let remote = download_and_verify(transport, ctx.opts, &name, hash, size, legacy)?;
        record_verified(ctx, &name, &remote.hash, remote.bytes.len() as u64, remote.etag.as_deref());
    }
    report.verified_names.insert(name);
    Ok(())
}
