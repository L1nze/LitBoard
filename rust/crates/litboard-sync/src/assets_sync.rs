//! 二进制附件、快照目录 ZIP 与截图批注 PNG 双向同步（对象先行不变式与原子落盘）。

use crate::SyncError;
use crate::envelope::reproject_primary_pdf;
use crate::ledger_store::{
    AssetLedgerStore, atomic_install_file, has_ledger_proof, record_ledger_object,
};
use crate::sanitize::safe_cloud_name;
use crate::snapshot_zip::{sha256_hex, sync_snapshot_dir};
use crate::webdav::{
    WebDavMethod, WebDavOptions, WebDavRequest, WebDavTransport, check_rate_limit,
    ensure_remote_folder_chain, join_url,
};
use litboard_protocol::{AttachmentSnapshot, PaperSnapshot, WorkspaceSnapshot};
use std::collections::BTreeSet;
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
    /// 命中本地缓存或签名免传核实数。
    pub verified: usize,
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
    /// 已知远端对象名清单（可选）。
    pub known_remote: Option<&'a BTreeSet<String>>,
    /// 持久化附件台账（更新上传/下载证明）。
    pub ledger: &'a mut AssetLedgerStore,
    /// 会话内已创建远端目录缓存。
    pub created_dirs: &'a mut BTreeSet<String>,
    /// 当前毫秒时间戳。
    pub now_ms: u64,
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
    default_cloud: String,
    target_path: PathBuf,
    content_type: &'static str,
}

/// 同步工作区全部未删除文献的二进制附件、快照目录与截图批注。
pub fn sync_workspace_assets<T: WebDavTransport>(
    transport: &mut T, workspace: &mut WorkspaceSnapshot, ctx: &mut AssetSyncContext<'_>,
) -> Result<AssetSyncReport, SyncError> {
    let mut report = AssetSyncReport::default();
    for paper in workspace.papers.iter_mut().filter(|p| p.deleted_at.is_none()) { sync_paper_assets(transport, paper, ctx, &mut report)?; }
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
    let mut f = FileRef {
        paper_id: pid, asset_id: &aid, is_snapshot: false, local_path: &mut att.path,
        cloud_name: &mut att.cloud_name, cloud_hash: &mut att.cloud_hash,
        cloud_size: &mut att.cloud_size, sync_signature: Some(&mut att.sync_signature),
        default_cloud, target_path, content_type: "application/octet-stream",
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
        let mut f = FileRef {
            paper_id: pid, asset_id: &ann.id, is_snapshot: true, local_path: &mut local_path,
            cloud_name: &mut cloud_name, cloud_hash: &mut ann.cloud_hash,
            cloud_size: &mut ann.cloud_size, sync_signature: None,
            default_cloud: format!("snapshots/{pid}/{}.png", ann.id), target_path, content_type: "image/png",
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
    if !f.local_path.is_empty() && Path::new(f.local_path.as_str()).is_file() {
        return upload_local_file(transport, f, ctx, report);
    }
    if let Some(cloud_name) = safe_cloud_name(f.cloud_name) {
        download_remote_file(transport, f, &cloud_name, ctx, report)?;
    }
    Ok(())
}

/// 上传本机常规文件（命中快速签名免读盘，遵循对象先行不变式）。
fn upload_local_file<T: WebDavTransport>(
    transport: &mut T, f: &mut FileRef<'_>, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
) -> Result<(), SyncError> {
    let meta = fs::metadata(f.local_path.as_str()).map_err(|e| SyncError::Storage(e.to_string()))?;
    let (existing, exp_hash) = (safe_cloud_name(f.cloud_name), f.cloud_hash.as_deref().unwrap_or("").to_ascii_lowercase());
    if let (Some(name), Some(sig)) = (&existing, f.sync_signature.as_deref())
        && !exp_hash.is_empty() && sig == &make_file_sig(&meta, &exp_hash) && !missing_remotely(ctx.known_remote, name)
    { report.verified_names.insert(name.clone()); report.verified += 1; return Ok(()); }
    let bytes = fs::read(f.local_path.as_str()).map_err(|e| SyncError::Storage(e.to_string()))?;
    let Some(cloud_name) = existing.or_else(|| safe_cloud_name(&f.default_cloud)) else {
        push_failure(report, f.paper_id, f.asset_id, f.is_snapshot, "云端对象名非法");
        return Ok(());
    };
    let (actual_hash, size) = (sha256_hex(&bytes), bytes.len() as u64);
    let exp_size = f.cloud_size.flatten().and_then(|v| u64::try_from(v).ok());
    if !ensure_uploaded(transport, ctx, report, &cloud_name, &actual_hash, size, &exp_hash,
        exp_size, bytes, f.content_type, f.paper_id, f.asset_id, f.is_snapshot)? { return Ok(()); }
    *f.cloud_name = cloud_name.clone();
    *f.cloud_hash = Some(actual_hash.clone());
    *f.cloud_size = Some(Some(size as i64));
    if let Some(sig) = f.sync_signature.as_deref_mut() { *sig = make_file_sig(&meta, &actual_hash); }
    report.verified_names.insert(cloud_name);
    Ok(())
}

/// 下载远端文件至本地缓存（已存在且 SHA-256 一致则免下载）。
fn download_remote_file<T: WebDavTransport>(
    transport: &mut T, f: &mut FileRef<'_>, cloud_name: &str, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
) -> Result<(), SyncError> {
    let (exp_hash, exp_size, target) = (f.cloud_hash.clone().unwrap_or_default(), f.cloud_size.flatten().and_then(|v| u64::try_from(v).ok()), f.target_path.clone());
    if target.is_file() && !exp_hash.is_empty() && let Ok(disk) = fs::read(&target)
        && sha256_hex(&disk).eq_ignore_ascii_case(&exp_hash) && exp_size.is_none_or(|s| s == disk.len() as u64)
    {
        bind_file(f, &target, &exp_hash, disk.len() as u64);
        report.verified_names.insert(cloud_name.to_owned());
        report.verified += 1;
        report.metadata_changed = true;
        return Ok(());
    }
    let (bytes, actual_hash) = match download_and_verify(transport, ctx.opts, cloud_name, &exp_hash, exp_size) {
        Ok(v) => v, Err(e) => return handle_asset_err(e, report, f.paper_id, f.asset_id, f.is_snapshot),
    };
    if let Err(e) = atomic_install_file(&target, &bytes) { return handle_asset_err(e, report, f.paper_id, f.asset_id, f.is_snapshot); }
    bind_file(f, &target, &actual_hash, bytes.len() as u64);
    record_ledger_object(ctx.ledger, &ctx.opts.folder_url, cloud_name, &actual_hash, bytes.len() as u64, ctx.now_ms);
    report.verified_names.insert(cloud_name.to_owned());
    report.downloaded += 1;
    report.metadata_changed = true;
    Ok(())
}

/// 按台账与远端清单判断是否需 `PUT` 上传，返回 `Ok(true)` 表示云端已落盘可写元数据。
#[allow(clippy::too_many_arguments)]
pub(crate) fn ensure_uploaded<T: WebDavTransport>(
    transport: &mut T, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
    cloud_name: &str, actual_hash: &str, size: u64, exp_hash: &str, exp_size: Option<u64>,
    body: Vec<u8>, content_type: &str, pid: &str, aid: &str, is_snapshot: bool,
) -> Result<bool, SyncError> {
    let need_put = (missing_remotely(ctx.known_remote, cloud_name) || exp_hash != actual_hash || exp_size != Some(size))
        && !has_ledger_proof(ctx.ledger, &ctx.opts.folder_url, cloud_name, actual_hash, size, ctx.known_remote);
    if !need_put { report.verified += 1; return Ok(true); }
    let rel_parent = cloud_name.rsplit_once('/').map_or("", |(p, _)| p);
    let full_rel = if rel_parent.is_empty() { "attachments".into() } else { format!("attachments/{rel_parent}") };
    let res = ensure_remote_folder_chain(transport, &ctx.opts.folder_url, &full_rel, &ctx.opts.headers, ctx.created_dirs)
        .and_then(|()| put_raw_object(transport, ctx, cloud_name, body, content_type));
    if let Err(err) = res { handle_asset_err(err, report, pid, aid, is_snapshot)?; return Ok(false); }
    record_ledger_object(ctx.ledger, &ctx.opts.folder_url, cloud_name, actual_hash, size, ctx.now_ms);
    report.uploaded += 1;
    report.metadata_changed = true;
    Ok(true)
}

/// 执行单次二进制对象 `PUT` 并检查限流与状态码。
fn put_raw_object<T: WebDavTransport>(
    transport: &mut T, ctx: &AssetSyncContext<'_>, cloud_name: &str, body: Vec<u8>, content_type: &str,
) -> Result<(), SyncError> {
    let mut headers = ctx.opts.headers.clone();
    headers.insert("Content-Type".into(), content_type.to_owned());
    let resp = transport.execute(WebDavRequest { method: WebDavMethod::Put, url: join_url(&ctx.opts.attachments_url, cloud_name), headers, body })?;
    check_rate_limit(&resp, None, ctx.now_ms)?;
    if !resp.is_success() { return Err(SyncError::Transport(format!("附件上传失败（HTTP {}）", resp.status))); }
    Ok(())
}

/// 下载远端对象并校验 SHA-256 与字节长度。
pub(crate) fn download_and_verify<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, cloud_name: &str, exp_hash: &str, exp_size: Option<u64>,
) -> Result<(Vec<u8>, String), SyncError> {
    let resp = transport.execute(WebDavRequest { method: WebDavMethod::Get, url: join_url(&opts.attachments_url, cloud_name), headers: opts.headers.clone(), body: Vec::new() })?;
    check_rate_limit(&resp, None, 0)?;
    if !resp.is_success() { return Err(SyncError::Transport(format!("附件下载失败（HTTP {}）", resp.status))); }
    let actual_hash = sha256_hex(&resp.body);
    if !exp_hash.is_empty() && !actual_hash.eq_ignore_ascii_case(exp_hash) { return Err(SyncError::InvalidPayload("附件 SHA-256 校验不匹配".into())); }
    if exp_size.is_some_and(|s| s != resp.body.len() as u64) { return Err(SyncError::InvalidPayload("附件字节长度校验不匹配".into())); }
    Ok((resp.body, actual_hash))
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
fn make_file_sig(meta: &fs::Metadata, hash: &str) -> String {
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
    format!("{}:{mtime}:{}", meta.len(), hash.to_ascii_lowercase())
}
/// 判断对象是否在已知远端清单中缺失。
pub(crate) fn missing_remotely(known: Option<&BTreeSet<String>>, name: &str) -> bool { known.is_some_and(|s| !s.contains(name)) }
/// 消毒本地路径单段名称。
pub(crate) fn sanitize_seg(raw: &str) -> String { raw.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect() }
/// 提取合法小写扩展名。
fn file_extension(name: &str, fallback: &str) -> String {
    Path::new(name).extension().and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.len() <= 12 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map_or_else(|| fallback.to_owned(), |e| format!(".{}", e.to_ascii_lowercase()))
}
/// 消毒附件落盘叶文件名。
fn safe_file_name(raw: &str, cloud: &str, default_cloud: &str) -> String {
    let pick = if !raw.trim().is_empty() { raw } else if !cloud.is_empty() { cloud } else { default_cloud };
    let leaf = pick.replace('\\', "/").rsplit('/').next().unwrap_or("attachment.bin").to_owned();
    let clean: String = leaf.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    if clean.is_empty() || clean == "." || clean == ".." { "attachment.bin".into() } else { clean }
}
