//! 二进制附件、快照目录 ZIP 与截图批注 PNG 双向同步（对象先行不变式与原子落盘）。

use crate::SyncError;
#[path = "asset_transfer.rs"]
mod asset_transfer;
pub(crate) use asset_transfer::{
    DownloadedObject, download_and_verify, ensure_uploaded, ledger_local_sig_matches,
    normalize_strong_etag, record_local_sig, record_verified, version_proven,
};
#[path = "asset_identity.rs"]
mod asset_identity;
pub(crate) use asset_identity::{legacy_attachment, verify_pinned_assets};
#[path = "asset_paths.rs"]
mod asset_paths;
#[path = "note_assets.rs"]
mod note_assets;
pub(crate) use asset_paths::{new_cache_path, sanitize_seg};
use asset_paths::{file_extension, safe_file_name};
use crate::envelope::reproject_primary_pdf;
use crate::ledger_store::{AssetLedgerStore, atomic_install_file};
use crate::sanitize::safe_cloud_name;
use crate::snapshot_zip::{sha256_hex, sync_snapshot_dir};
use crate::webdav::{
    WebDavMethod, WebDavOptions, WebDavRequest, WebDavTransport, check_rate_limit,
    ensure_remote_folder_chain, join_url,
};
use litboard_protocol::{AttachmentSnapshot, PaperSnapshot, WorkspaceSnapshot};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// 单个附件或截图同步失败明细。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetSyncFailure {
    /// 所属文献 ID。
    pub paper_id: String,
    /// 所属附件或批注 ID。
    pub asset_id: String,
    /// 是否为快照目录或截图批注。
    pub is_snapshot: bool,
    /// 失败原因说明。
    pub message: String,
}

/// 附件双向同步汇总报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetSyncReport {
    /// 本轮上传对象数。
    pub uploaded: usize,
    /// 本轮下载对象数。
    pub downloaded: usize,
    /// 本轮复用与远端核验通过总数。
    pub verified: usize,
    /// 命中本地签名或强版本缓存的免读复用数。
    pub reused: usize,
    /// 单项失败明细（不含限流与取消）。
    pub failures: Vec<AssetSyncFailure>,
    /// 本轮已核实的云端对象名集合（供 `sanitize_cloud_assets` 放行）。
    pub verified_names: BTreeSet<String>,
    /// 工作区中是否有附件云端元数据或本机路径被更新。
    pub metadata_changed: bool,
}

/// 附件同步运行上下文。
pub struct AssetSyncContext<'a> {
    /// WebDAV 目录与认证配置。
    pub opts: &'a WebDavOptions,
    /// 本机配置目录（下载落盘至 `synced-attachments/`）。
    pub config_dir: &'a Path,
    /// 远端对象名与本轮观察到的 ETag。
    pub known_remote: &'a mut BTreeMap<String, String>,
    /// 远端对象名与本轮观察到的字节长度。
    pub known_sizes: Option<&'a mut BTreeMap<String, u64>>,
    /// 同步前核对的云端题录（旧版无摘要来源）。
    pub remote_workspace: Option<&'a WorkspaceSnapshot>,
    /// 持久化附件台账（更新上传/下载证明）。
    pub ledger: &'a mut AssetLedgerStore,
    /// 会话内已创建远端目录缓存。
    pub created_dirs: &'a mut BTreeSet<String>,
    /// 当前毫秒时间戳。
    pub now_ms: u64,
    /// 尚未落盘的新增核验计数（达到阈值触发增量持久化）。
    pub ledger_dirty: usize,
    /// 实时节流状态句柄（增量落盘台账前同步最新请求记录与限流恢复时刻）。
    pub pacer_state: Option<std::sync::Arc<std::sync::Mutex<crate::pacer::PacerState>>>,
    /// 可选进度回调（用于向界面推送实时同步进度文本）。
    pub on_progress: Option<&'a dyn Fn(String)>,
    /// 增量静默同步预核验通过的对象名集合（免读免查跳过）。
    pub skip_verified: Option<&'a BTreeSet<String>>,
}

/// 单文件/截图附件的共享可变引用包。
struct FileRef<'a> {
    paper_id: &'a str,
    asset_id: &'a str,
    is_snapshot: bool,
    local_path: &'a mut String,
    cloud_name: &'a mut String,
    cloud_hash: &'a mut Option<String>,
    cloud_size: &'a mut Option<Option<i64>>,
    sync_signature: Option<&'a mut String>,
    legacy_source: bool,
    default_cloud: String,
    target_path: PathBuf,
    content_type: &'static str,
}

/// 同步全部有效文献与笔记资产。
pub fn sync_workspace_assets<T: WebDavTransport>(
    transport: &mut T, workspace: &mut WorkspaceSnapshot, ctx: &mut AssetSyncContext<'_>,
) -> Result<AssetSyncReport, SyncError> {
    let key = crate::ledger_store::remote_key(ctx.opts);
    if ctx.ledger.remote_key.as_deref() != Some(key.as_str()) {
        *ctx.ledger = AssetLedgerStore { version: 2, remote_key: Some(key), ..Default::default() };
    }
    let mut report = AssetSyncReport::default();
    let total_papers = workspace.papers.iter().filter(|p| p.deleted_at.is_none()).count();
    let mut done_papers = 0usize;
    for paper in workspace.papers.iter_mut().filter(|p| p.deleted_at.is_none()) {
        sync_paper_assets(transport, paper, ctx, &mut report)?;
        done_papers += 1;
        if let Some(cb) = ctx.on_progress && (done_papers == total_papers || done_papers.is_multiple_of(5)) {
            let remote_verified = report.verified.saturating_sub(report.reused);
            cb(format!("正在同步附件（{done_papers}/{total_papers}，上传 {} / 复用 {} / 核验 {}）…",
                report.uploaded, report.reused, remote_verified));
        }
    }
    for note in workspace.notes.iter_mut().filter(|n| n.deleted_at.is_none()) {
        note_assets::sync_note_assets(transport, note, ctx, &mut report)?;
    }
    Ok(report)
}

/// 同步单篇文献的附件、快照目录与截图批注，并刷新主 PDF 投影。
fn sync_paper_assets<T: WebDavTransport>(
    transport: &mut T, paper: &mut PaperSnapshot, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
) -> Result<(), SyncError> {
    let (pid, primary_id) = (paper.id.as_str().to_owned(), paper.attachments.iter().find(|a| a.kind == "pdf").map(|a| a.id.as_str().to_owned()));
    for att in &mut paper.attachments {
        if att.kind == "snapshot" { sync_snapshot_dir(transport, &pid, att, ctx, report)?; }
        else { sync_regular_att(transport, &pid, primary_id.as_deref(), att, ctx, report)?; }
    }
    sync_ann_snapshots(transport, &pid, paper, ctx, report)?;
    reproject_primary_pdf(paper);
    Ok(())
}

/// 同步单条常规文件附件。
fn sync_regular_att<T: WebDavTransport>(
    transport: &mut T, pid: &str, primary_id: Option<&str>,
    att: &mut AttachmentSnapshot, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
) -> Result<(), SyncError> {
    let aid = att.id.as_str().to_owned();
    let default_cloud = if primary_id == Some(aid.as_str()) { format!("{pid}.pdf") }
        else { format!("{pid}/{aid}{}", file_extension(&att.file_name, ".pdf")) };
    let fname = safe_file_name(&att.file_name, &att.cloud_name, &default_cloud);
    let target_path = ctx.config_dir.join("synced-attachments/items").join(sanitize_seg(pid))
        .join(format!("{}_{fname}", sanitize_seg(&aid)));
    let legacy_source = asset_identity::legacy_attachment(ctx, pid, &aid, &att.cloud_name);
    let mut f = FileRef {
        paper_id: pid, asset_id: &aid, is_snapshot: false, local_path: &mut att.path,
        cloud_name: &mut att.cloud_name, cloud_hash: &mut att.cloud_hash,
        cloud_size: &mut att.cloud_size, sync_signature: Some(&mut att.sync_signature),
        legacy_source, default_cloud, target_path, content_type: "application/octet-stream",
    };
    sync_single_file(transport, &mut f, ctx, report)
}

/// 同步文献中的全部截图批注 PNG。
fn sync_ann_snapshots<T: WebDavTransport>(
    transport: &mut T, pid: &str, paper: &mut PaperSnapshot,
    ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
) -> Result<(), SyncError> {
    for ann in paper.pdf_annotations.iter_mut().filter(|a| a.kind == "snapshot") {
        let mut local_path = ann.image_path.clone().unwrap_or_default();
        let mut cloud_name = ann.cloud_name.clone().unwrap_or_default();
        let target_path = ctx.config_dir.join("synced-attachments/snapshots")
            .join(sanitize_seg(pid)).join(format!("{}.png", sanitize_seg(&ann.id)));
        let legacy_source = asset_identity::legacy_annotation(ctx, pid, &ann.id, &cloud_name);
        let mut f = FileRef {
            paper_id: pid, asset_id: &ann.id, is_snapshot: true, local_path: &mut local_path,
            cloud_name: &mut cloud_name, cloud_hash: &mut ann.cloud_hash,
            cloud_size: &mut ann.cloud_size, sync_signature: None,
            legacy_source, default_cloud: format!("snapshots/{pid}/{}.png", ann.id), target_path, content_type: "image/png",
        };
        sync_single_file(transport, &mut f, ctx, report)?;
        ann.image_path = (!local_path.is_empty()).then_some(local_path);
        ann.cloud_name = (!cloud_name.is_empty()).then_some(cloud_name);
    }
    Ok(())
}

/// 单文件双向同步入口：本机文件存在走上传/免传，否则按云端名下载校验。
fn sync_single_file<T: WebDavTransport>(
    transport: &mut T, f: &mut FileRef<'_>, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
) -> Result<(), SyncError> {
    if let Some(name) = safe_cloud_name(f.cloud_name) && ctx.skip_verified.is_some_and(|s| s.contains(&name)) {
        report.verified_names.insert(name); report.verified += 1; report.reused += 1; return Ok(());
    }
    if !f.local_path.is_empty() && Path::new(f.local_path.as_str()).is_file() {
        return upload_local_file(transport, f, ctx, report);
    }
    if let Some(cloud_name) = safe_cloud_name(f.cloud_name) {
        download_remote_file(transport, f, &cloud_name, ctx, report)?;
    } else if !f.cloud_name.is_empty() {
        push_failure(report, f.paper_id, f.asset_id, f.is_snapshot, "云端对象名非法");
    }
    Ok(())
}

/// 依据本机快速签名与远端版本核验附件。
fn upload_local_file<T: WebDavTransport>(
    transport: &mut T, f: &mut FileRef<'_>, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
) -> Result<(), SyncError> {
    let meta = fs::metadata(f.local_path.as_str()).map_err(|e| SyncError::Storage(e.to_string()))?;
    let (existing, exp_hash) = (safe_cloud_name(f.cloud_name), f.cloud_hash.as_deref().unwrap_or("").to_ascii_lowercase());
    let exp_size = f.cloud_size.flatten().and_then(|v| u64::try_from(v).ok());
    if let Some(name) = &existing && exp_size == Some(meta.len()) {
        let sig = make_file_sig(&meta, &exp_hash);
        let unchanged = f.sync_signature.as_deref().map_or_else(|| ledger_local_sig_matches(ctx, name, &sig), |s| *s == sig);
        if unchanged && version_proven(ctx, name, &exp_hash, exp_size) {
            record_local_sig(ctx, name, &sig);
            report.verified_names.insert(name.clone()); report.verified += 1; report.reused += 1; return Ok(());
        }
    }
    let bytes = fs::read(f.local_path.as_str()).map_err(|e| SyncError::Storage(e.to_string()))?;
    let Some(cloud_name) = existing.or_else(|| safe_cloud_name(&f.default_cloud)) else {
        push_failure(report, f.paper_id, f.asset_id, f.is_snapshot, "云端对象名非法"); return Ok(());
    };
    let (actual_hash, size) = (sha256_hex(&bytes), bytes.len() as u64);
    let Some(cloud_name) = ensure_uploaded(transport, ctx, report, &cloud_name, &actual_hash,
        &exp_hash, &bytes, f.content_type, f.paper_id, f.asset_id, f.is_snapshot)? else { return Ok(()); };
    let sig = make_file_sig(&meta, &actual_hash);
    record_local_sig(ctx, &cloud_name, &sig);
    *f.cloud_name = cloud_name.clone();
    *f.cloud_hash = Some(actual_hash);
    *f.cloud_size = Some(Some(size as i64));
    if let Some(dst) = f.sync_signature.as_deref_mut() { *dst = sig; }
    report.verified_names.insert(cloud_name);
    Ok(())
}

/// 核验并下载远端文件或复用正确缓存。
fn download_remote_file<T: WebDavTransport>(
    transport: &mut T, f: &mut FileRef<'_>, cloud_name: &str, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
) -> Result<(), SyncError> {
    let (exp_hash, exp_size, target) = (f.cloud_hash.clone().unwrap_or_default(), f.cloud_size.flatten().and_then(|v| u64::try_from(v).ok()), f.target_path.clone());
    if target.is_file() && !exp_hash.is_empty() && let Ok(disk) = fs::read(&target)
        && sha256_hex(&disk).eq_ignore_ascii_case(&exp_hash) && exp_size.is_none_or(|s| s == disk.len() as u64)
    {
        bind_file(f, &target, &exp_hash, disk.len() as u64);
        report.metadata_changed = true;
        return upload_local_file(transport, f, ctx, report);
    }
    let downloaded = match download_and_verify(transport, ctx.opts, cloud_name, &exp_hash, exp_size, f.legacy_source) {
        Ok(v) => v, Err(e) => return handle_asset_err(e, report, f.paper_id, f.asset_id, f.is_snapshot),
    };
    let target = if target.exists() { new_cache_path(&target, &downloaded.hash) } else { target };
    if let Err(e) = atomic_install_file(&target, &downloaded.bytes) { return handle_asset_err(e, report, f.paper_id, f.asset_id, f.is_snapshot); }
    bind_file(f, &target, &downloaded.hash, downloaded.bytes.len() as u64);
    record_verified(ctx, cloud_name, &downloaded.hash, downloaded.bytes.len() as u64, downloaded.etag.as_deref());
    if let Ok(meta) = fs::metadata(&target) { record_local_sig(ctx, cloud_name, &make_file_sig(&meta, &downloaded.hash)); }
    report.verified_names.insert(cloud_name.to_owned());
    report.downloaded += 1;
    report.metadata_changed = true;
    Ok(())
}

/// 回填已下载或缓存命中文件的本地路径、哈希与签名。
fn bind_file(f: &mut FileRef<'_>, target: &Path, hash: &str, size: u64) {
    *f.local_path = target.to_string_lossy().into_owned();
    *f.cloud_hash = Some(hash.to_ascii_lowercase());
    *f.cloud_size = Some(Some(size as i64));
    if let Some(sig) = f.sync_signature.as_deref_mut() && let Ok(meta) = fs::metadata(target) { *sig = make_file_sig(&meta, hash); }
}

/// 遇限流或取消立即中止，其余单项错误记入报告不阻断其他文献。
pub(crate) fn handle_asset_err(err: SyncError, report: &mut AssetSyncReport, pid: &str, aid: &str, snap: bool) -> Result<(), SyncError> {
    if matches!(&err, SyncError::RateLimited(_)) || matches!(&err, SyncError::Transport(m) if m.contains("已取消")) { return Err(err); }
    push_failure(report, pid, aid, snap, &err.to_string());
    Ok(())
}

/// 向报告追加单条失败记录。
pub(crate) fn push_failure(report: &mut AssetSyncReport, pid: &str, aid: &str, is_snapshot: bool, msg: &str) {
    report.failures.push(AssetSyncFailure { paper_id: pid.to_owned(), asset_id: aid.to_owned(), is_snapshot, message: msg.to_owned() });
}
/// 生成本机文件快速同步签名。
pub(crate) fn make_file_sig(meta: &fs::Metadata, hash: &str) -> String {
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
    format!("{}:{mtime}:{}", meta.len(), hash.to_ascii_lowercase())
}
