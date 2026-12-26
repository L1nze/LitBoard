//! 静默自动同步的增量脏集分析：本地核对洁净资产，仅对变更项执行远端核验。

use crate::assets_sync::{AssetSyncReport, make_file_sig, normalize_strong_etag, sanitize_seg};
use crate::ledger_store::{AssetLedgerStore, FullSyncCommitParams, remote_key};
use crate::pins::{PinMap, apply_pins_to_workspace};
use crate::plan_apply::AppliedSyncPlan;
use crate::sanitize::{collect_registered_cloud_names, safe_cloud_name, sanitize_cloud_assets};
use crate::snapshot_zip::snapshot_dir_listing_signature;
use crate::webdav::{RemoteLibraryState, WebDavOptions, join_url};
use litboard_protocol::{
    AnnotationSnapshot, AttachmentSnapshot, NoteAssetSnapshot, NoteSnapshot, PaperSnapshot,
    WorkspaceSnapshot,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// 局部增量同步所需的预核验与脏集合。
pub(super) struct DirtyScope {
    pub(super) pre_verified: BTreeSet<String>,
    pub(super) dirty_candidates: BTreeSet<String>,
    pub(super) dirty_pending: BTreeMap<String, usize>,
}

/// 静默自动同步的增量核验计划。
pub(super) enum IncrementalPlan {
    /// 全部活动与保留资产均洁净就绪，零附件网络请求。
    SkipAll(AssetSyncReport),
    /// 仅探测与同步脏对象，洁净对象免读免查跳过。
    Partial(DirtyScope),
    /// 执行全量附件核验（手动同步或首次上传）。
    Full,
}

#[derive(Default)]
struct DirtyScan {
    clean_names: BTreeSet<String>,
    dirty_candidates: BTreeSet<String>,
    dirty_pending: BTreeMap<String, usize>,
    clean_local_count: usize,
    has_dirty: bool,
}

/// 分析静默自动同步中的洁净与脏资产集合。
pub(super) fn plan_incremental_sync(
    p: &FullSyncCommitParams<'_>, applied: &AppliedSyncPlan,
    baseline: &RemoteLibraryState, ledger: &AssetLedgerStore,
) -> IncrementalPlan {
    if !p.skip_unchanged_assets || !baseline.exists { return IncrementalPlan::Full; }
    let pinned = apply_pins_to_workspace(&applied.local_workspace, &applied.pins);
    let mut scan = DirtyScan::default();
    scan_local_workspace(&applied.local_workspace, p.opts, ledger, &mut scan);
    scan_pinned_workspace(&pinned, &applied.pins, p.opts, ledger, &mut scan);
    for dirty in &scan.dirty_candidates { scan.clean_names.remove(dirty); }
    if !scan.has_dirty && scan.dirty_candidates.is_empty() && scan.dirty_pending.is_empty()
        && all_pinned_verified(&pinned, &scan.clean_names)
    {
        return IncrementalPlan::SkipAll(AssetSyncReport {
            verified: scan.clean_local_count,
            reused: scan.clean_local_count,
            verified_names: scan.clean_names,
            ..Default::default()
        });
    }
    IncrementalPlan::Partial(DirtyScope {
        pre_verified: scan.clean_names,
        dirty_candidates: scan.dirty_candidates,
        dirty_pending: scan.dirty_pending,
    })
}

/// 确认保留后工作区全部已登记资产均被洁净集合覆盖。
fn all_pinned_verified(pinned: &WorkspaceSnapshot, clean: &BTreeSet<String>) -> bool {
    if !collect_registered_cloud_names(pinned).is_subset(clean) { return false; }
    let scope = super::scope::active_scope(pinned);
    sanitize_cloud_assets(pinned, clean, Some(&BTreeSet::new()), Some(&scope)).stripped == 0
}

/// 扫描活动文献与笔记中的全部本地资产。
fn scan_local_workspace(ws: &WorkspaceSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore, scan: &mut DirtyScan) {
    for paper in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        scan_paper_assets(paper, opts, ledger, scan);
    }
    for note in ws.notes.iter().filter(|n| n.deleted_at.is_none()) {
        scan_note_assets(note, opts, ledger, scan);
    }
}

/// 扫描单篇活动文献的附件、快照目录与截图批注。
fn scan_paper_assets(paper: &PaperSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore, scan: &mut DirtyScan) {
    let pid = paper.id.as_str();
    let primary = paper.attachments.iter().find(|a| a.kind == "pdf").map(|a| &a.id);
    for att in &paper.attachments {
        if let Some(name) = attachment_clean(att, opts, ledger) {
            scan.clean_names.insert(name);
            scan.clean_local_count += 1;
        } else {
            mark_dirty_attachment(pid, primary == Some(&att.id), att, scan);
        }
    }
    for ann in paper.pdf_annotations.iter().filter(|a| a.kind == "snapshot") {
        if let Some(name) = ann_snapshot_clean(ann, opts, ledger) {
            scan.clean_names.insert(name);
            scan.clean_local_count += 1;
        } else {
            mark_dirty_annotation(pid, ann, scan);
        }
    }
}

/// 标记脏文献附件并记录其候选对象或待补父目录。
fn mark_dirty_attachment(pid: &str, is_primary: bool, att: &AttachmentSnapshot, scan: &mut DirtyScan) {
    scan.has_dirty = true;
    if let Some(name) = safe_cloud_name(&att.cloud_name) {
        scan.dirty_candidates.insert(name);
        return;
    }
    let path = Path::new(&att.path);
    let target = if att.kind == "snapshot" && path.is_dir() {
        format!("{pid}/{}.zip", att.id.as_str())
    } else if att.kind != "snapshot" && path.is_file() {
        if is_primary { format!("{pid}.pdf") } else { format!("{pid}/{}.pdf", att.id.as_str()) }
    } else { return; };
    add_pending_parent(&mut scan.dirty_pending, &target);
}

/// 标记脏截图批注并记录其候选对象或待补父目录。
fn mark_dirty_annotation(pid: &str, ann: &AnnotationSnapshot, scan: &mut DirtyScan) {
    scan.has_dirty = true;
    if let Some(name) = safe_cloud_name(ann.cloud_name.as_deref().unwrap_or("")) {
        scan.dirty_candidates.insert(name);
    } else if ann.image_path.as_deref().is_some_and(|p| Path::new(p).is_file()) {
        add_pending_parent(&mut scan.dirty_pending, &format!("snapshots/{pid}/{}.png", ann.id));
    }
}

/// 扫描单条活动笔记的内嵌资产。
fn scan_note_assets(note: &NoteSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore, scan: &mut DirtyScan) {
    for asset in note.assets.as_deref().unwrap_or(&[]) {
        if let Some(name) = note_asset_clean(asset, opts, ledger) {
            scan.clean_names.insert(name);
            scan.clean_local_count += 1;
        } else {
            scan.has_dirty = true;
            if let Some(name) = safe_cloud_name(&asset.cloud_name) {
                scan.dirty_candidates.insert(name);
            } else if Path::new(&asset.path).is_file() {
                add_pending_parent(&mut scan.dirty_pending, &format!("notes/{}/pending", sanitize_seg(&note.id)));
            }
        }
    }
}

/// 扫描保留分叉中远端资产的台账凭证。
fn scan_pinned_workspace(
    pinned: &WorkspaceSnapshot, pins: &PinMap, opts: &WebDavOptions,
    ledger: &AssetLedgerStore, scan: &mut DirtyScan,
) {
    if pins.is_empty() { return; }
    for paper in pinned.papers.iter().filter(|p| p.deleted_at.is_none() && pins.contains_key(&format!("papers:{}", p.id.as_str()))) {
        for att in &paper.attachments {
            scan_pinned_ref(&att.cloud_name, att.cloud_hash.as_deref().unwrap_or(""), att.cloud_size.flatten(), opts, ledger, scan);
        }
        for ann in paper.pdf_annotations.iter().filter(|a| a.kind == "snapshot") {
            let name = ann.cloud_name.as_deref().unwrap_or("");
            scan_pinned_ref(name, ann.cloud_hash.as_deref().unwrap_or(""), ann.cloud_size.flatten(), opts, ledger, scan);
        }
    }
    for note in pinned.notes.iter().filter(|n| n.deleted_at.is_none() && pins.contains_key(&format!("notes:{}", n.id))) {
        for asset in note.assets.as_deref().unwrap_or(&[]) {
            scan_pinned_ref(&asset.cloud_name, &asset.cloud_hash, asset.cloud_size, opts, ledger, scan);
        }
    }
}

/// 核对单条保留远端登记并归入洁净或脏集合。
fn scan_pinned_ref(
    raw_name: &str, hash: &str, size: Option<i64>, opts: &WebDavOptions,
    ledger: &AssetLedgerStore, scan: &mut DirtyScan,
) {
    if raw_name.is_empty() { return; }
    let Some(name) = safe_cloud_name(raw_name) else { scan.has_dirty = true; return; };
    let clean = size.and_then(|v| u64::try_from(v).ok())
        .is_some_and(|len| ledger_has_strong_proof(ledger, opts, &name, hash, len, None));
    if clean { scan.clean_names.insert(name); }
    else { scan.has_dirty = true; scan.dirty_candidates.insert(name); }
}

/// 核对单条文献附件或快照目录是否洁净且与台账一致。
fn attachment_clean(att: &AttachmentSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> Option<String> {
    let name = safe_cloud_name(&att.cloud_name)?;
    let hash = att.cloud_hash.as_deref().filter(|h| !h.is_empty())?;
    let size = att.cloud_size.flatten().and_then(|v| u64::try_from(v).ok())?;
    if att.path.is_empty() || !ledger_has_strong_proof(ledger, opts, &name, hash, size, None) { return None; }
    let path = Path::new(&att.path);
    if att.kind == "snapshot" {
        if !path.is_dir() { return None; }
        let list_sig = snapshot_dir_listing_signature(path).ok()?;
        return (att.sync_signature == format!("{list_sig}:{}", hash.to_ascii_lowercase())).then_some(name);
    }
    let meta = fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() == size && att.sync_signature == make_file_sig(&meta, hash)).then_some(name)
}

/// 核对单条截图批注本地文件签名与台账强凭证。
fn ann_snapshot_clean(ann: &AnnotationSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> Option<String> {
    let name = safe_cloud_name(ann.cloud_name.as_deref().unwrap_or(""))?;
    let hash = ann.cloud_hash.as_deref().filter(|h| !h.is_empty())?;
    let size = ann.cloud_size.flatten().and_then(|v| u64::try_from(v).ok())?;
    let path = ann.image_path.as_deref().filter(|p| !p.is_empty())?;
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() != size { return None; }
    let sig = make_file_sig(&meta, hash);
    ledger_has_strong_proof(ledger, opts, &name, hash, size, Some(&sig)).then_some(name)
}

/// 核对单条笔记资产本地文件签名与台账强凭证。
fn note_asset_clean(asset: &NoteAssetSnapshot, opts: &WebDavOptions, ledger: &AssetLedgerStore) -> Option<String> {
    let name = safe_cloud_name(&asset.cloud_name)?;
    if asset.cloud_hash.is_empty() || asset.path.is_empty() { return None; }
    let size = asset.cloud_size.and_then(|v| u64::try_from(v).ok())?;
    let meta = fs::metadata(&asset.path).ok()?;
    if !meta.is_file() || meta.len() != size { return None; }
    let sig = make_file_sig(&meta, &asset.cloud_hash);
    ledger_has_strong_proof(ledger, opts, &name, &asset.cloud_hash, size, Some(&sig)).then_some(name)
}

/// 将合法待补目标的直接父目录计入待探测集合。
fn add_pending_parent(pending: &mut BTreeMap<String, usize>, target: &str) {
    if let Some(name) = safe_cloud_name(target) {
        let parent = name.rsplit_once('/').map_or("", |(p, _)| p);
        *pending.entry(parent.to_owned()).or_default() += 1;
    }
}

/// 确认同源台账已记录该对象的摘要、长度、地址、强 ETag 及可选本地签名。
fn ledger_has_strong_proof(
    ledger: &AssetLedgerStore, opts: &WebDavOptions, name: &str, hash: &str, size: u64,
    required_sig: Option<&str>,
) -> bool {
    let key = remote_key(opts);
    if hash.is_empty() || ledger.remote_key.as_deref() != Some(key.as_str()) { return false; }
    if key.starts_with('\n') && opts.headers.keys().any(|k| k.eq_ignore_ascii_case("Authorization")) { return false; }
    let folder = opts.folder_url.trim().trim_end_matches('/');
    ledger.folders.get(folder).and_then(|b| b.objects.get(name)).is_some_and(|obj| {
        obj.hash.eq_ignore_ascii_case(hash)
            && obj.size == size
            && obj.object_url.as_deref() == Some(&join_url(&opts.attachments_url, name))
            && obj.etag.as_deref().and_then(normalize_strong_etag).is_some()
            && required_sig.is_none_or(|sig| obj.local_sig.as_deref() == Some(sig))
    })
}
