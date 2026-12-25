//! 稳态自动同步快速路径：本地与云端均无变化时跳过全量附件核验。

use crate::assets_sync::{AssetSyncReport, make_file_sig};
use crate::envelope::{SyncEnvelope, create_sync_envelope};
use crate::ledger_store::{AssetLedgerStore, FullSyncCommitParams, remote_key};
use crate::pins::{PinMap, apply_pins_to_workspace};
use crate::plan_apply::AppliedSyncPlan;
use crate::sanitize::{collect_registered_cloud_names, safe_cloud_name, sanitize_cloud_assets};
use crate::snapshot_zip::snapshot_dir_listing_signature;
use crate::webdav::{RemoteLibraryState, WebDavOptions, join_url};
use litboard_protocol::{AttachmentSnapshot, NoteSnapshot, PaperSnapshot, WorkspaceSnapshot};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// 稳态无变化且本机活动资产均就绪时跳过附件核验。
pub(super) fn try_skip_unchanged_assets(
    p: &FullSyncCommitParams<'_>, applied: &AppliedSyncPlan,
    baseline: &RemoteLibraryState, ledger: &AssetLedgerStore,
    same_env: fn(&SyncEnvelope, &SyncEnvelope) -> bool,
) -> Option<AssetSyncReport> {
    if !p.skip_unchanged_assets || !baseline.exists { return None; }
    let pinned = apply_pins_to_workspace(&applied.local_workspace, &applied.pins);
    let verified_names = collect_registered_cloud_names(&pinned);
    let sanitized = sanitize_cloud_assets(
        &pinned, &verified_names, Some(&BTreeSet::new()), Some(&super::scope::active_scope(&pinned)),
    );
    if sanitized.stripped != 0 || !same_env(&create_sync_envelope(&sanitized.workspace), &baseline.envelope) {
        return None;
    }
    let count = count_ready_local_assets(&applied.local_workspace, p.opts, ledger)?;
    if !pinned_refs_ready(&pinned, &applied.pins, p.opts, ledger) { return None; }
    Some(AssetSyncReport { verified: count, reused: count, verified_names, ..Default::default() })
}

/// 核对全部活动文献与笔记资产是否已就绪。
fn count_ready_local_assets(ws: &WorkspaceSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> Option<usize> {
    let mut count = 0usize;
    for paper in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        count += count_ready_paper_assets(paper, opts, ledger)?;
    }
    for note in ws.notes.iter().filter(|n| n.deleted_at.is_none()) {
        count += count_ready_note_assets(note, opts, ledger)?;
    }
    Some(count)
}

/// 核对单篇活动文献的附件、快照目录与截图批注。
fn count_ready_paper_assets(paper: &PaperSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> Option<usize> {
    let mut count = 0usize;
    for att in &paper.attachments {
        if !attachment_ready(att, opts, ledger) { return None; }
        count += 1;
    }
    for ann in paper.pdf_annotations.iter().filter(|a| a.kind == "snapshot") {
        let name = safe_cloud_name(ann.cloud_name.as_deref().unwrap_or(""))?;
        let hash = ann.cloud_hash.as_deref().filter(|h| !h.is_empty())?;
        let size = ann.cloud_size.flatten().and_then(|v| u64::try_from(v).ok())?;
        let path = ann.image_path.as_deref().filter(|p| !p.is_empty())?;
        if !file_size_ready(Path::new(path), size) || !ledger_has_proof(ledger, opts, &name, hash, size) {
            return None;
        }
        count += 1;
    }
    Some(count)
}

/// 核对单条文献附件或快照目录是否与登记一致。
fn attachment_ready(att: &AttachmentSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> bool {
    let Some(name) = safe_cloud_name(&att.cloud_name) else { return false; };
    let Some(hash) = att.cloud_hash.as_deref().filter(|h| !h.is_empty()) else { return false; };
    let Some(size) = att.cloud_size.flatten().and_then(|v| u64::try_from(v).ok()) else { return false; };
    if att.path.is_empty() || !ledger_has_proof(ledger, opts, &name, hash, size) { return false; }
    let path = Path::new(&att.path);
    if att.kind == "snapshot" {
        if !path.is_dir() { return false; }
        let Ok(list_sig) = snapshot_dir_listing_signature(path) else { return false; };
        return att.sync_signature == format!("{list_sig}:{}", hash.to_ascii_lowercase());
    }
    let Ok(meta) = fs::metadata(path) else { return false; };
    meta.is_file() && meta.len() == size && att.sync_signature == make_file_sig(&meta, hash)
}

/// 核对单条活动笔记的内嵌资产是否与登记一致。
fn count_ready_note_assets(note: &NoteSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> Option<usize> {
    let mut count = 0usize;
    for asset in note.assets.as_deref().unwrap_or(&[]) {
        let name = safe_cloud_name(&asset.cloud_name)?;
        if asset.cloud_hash.is_empty() || asset.path.is_empty() { return None; }
        let size = asset.cloud_size.and_then(|v| u64::try_from(v).ok())?;
        if !file_size_ready(Path::new(&asset.path), size) || !ledger_has_proof(ledger, opts, &name, &asset.cloud_hash, size) {
            return None;
        }
        count += 1;
    }
    Some(count)
}

/// 核对保留分叉中的远端资产是否均已登记入账。
fn pinned_refs_ready(pinned: &WorkspaceSnapshot, pins: &PinMap, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> bool {
    if pins.is_empty() { return true; }
    for paper in pinned.papers.iter().filter(|p| p.deleted_at.is_none() && pins.contains_key(&format!("papers:{}", p.id.as_str()))) {
        if !paper_refs_in_ledger(paper, opts, ledger) { return false; }
    }
    for note in pinned.notes.iter().filter(|n| n.deleted_at.is_none() && pins.contains_key(&format!("notes:{}", n.id))) {
        for asset in note.assets.as_deref().unwrap_or(&[]) {
            if !ref_in_ledger(&asset.cloud_name, &asset.cloud_hash, asset.cloud_size, opts, ledger) { return false; }
        }
    }
    true
}

/// 核对保留文献中的远端附件与截图台账。
fn paper_refs_in_ledger(paper: &PaperSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> bool {
    for att in &paper.attachments {
        if !ref_in_ledger(&att.cloud_name, att.cloud_hash.as_deref().unwrap_or(""), att.cloud_size.flatten(), opts, ledger) {
            return false;
        }
    }
    for ann in paper.pdf_annotations.iter().filter(|a| a.kind == "snapshot") {
        let name = ann.cloud_name.as_deref().unwrap_or("");
        if !ref_in_ledger(name, ann.cloud_hash.as_deref().unwrap_or(""), ann.cloud_size.flatten(), opts, ledger) {
            return false;
        }
    }
    true
}

/// 核对单条保留登记是否存在对应台账记录。
fn ref_in_ledger(name: &str, hash: &str, size: Option<i64>, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> bool {
    if name.is_empty() { return true; }
    let Some(name) = safe_cloud_name(name) else { return false; };
    let Some(size) = size.and_then(|v| u64::try_from(v).ok()) else { return false; };
    ledger_has_proof(ledger, opts, &name, hash, size)
}

/// 确认本机普通文件存在且字节长度匹配。
fn file_size_ready(path: &Path, size: u64) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == size)
}

/// 确认同源台账已记录该对象的摘要、长度与地址。
fn ledger_has_proof(ledger: &AssetLedgerStore, opts: &WebDavOptions, name: &str, hash: &str, size: u64) -> bool {
    let key = remote_key(opts);
    if hash.is_empty() || ledger.remote_key.as_deref() != Some(key.as_str()) { return false; }
    if key.starts_with('\n') && opts.headers.keys().any(|k| k.eq_ignore_ascii_case("Authorization")) { return false; }
    let folder = opts.folder_url.trim().trim_end_matches('/');
    ledger.folders.get(folder).and_then(|b| b.objects.get(name)).is_some_and(|obj| {
        obj.hash.eq_ignore_ascii_case(hash)
            && obj.size == size
            && obj.object_url.as_deref() == Some(&join_url(&opts.attachments_url, name))
    })
}
