//! 同步基线、保留表、附件/限流台账的磁盘原子持久化及完整云同步提交管线。

use crate::SyncError;
use crate::assets_sync::{AssetSyncContext, AssetSyncReport, sync_workspace_assets};
use crate::backup::backup_cloud_library;
use crate::envelope::create_sync_envelope;
use crate::pacer::{PacedTransport, PacerState, RateLimitPause, WebDavPacer};
use crate::pins::{PinMap, apply_pins_to_workspace};
use crate::plan_apply::AppliedSyncPlan;
use crate::portable_config::{PortableConfigPayload, sync_portable_config};
use crate::sanitize::sanitize_cloud_assets;
use crate::webdav::{
    WebDavOptions, WebDavTransport, conditional_put, ensure_remote_folder_chain,
    read_remote_library, verify_remote_library_write, walk_remote_assets,
};
use litboard_protocol::WorkspaceSnapshot;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SYNC_BASE_FILE: &str = "sync-base.json";
const SYNC_PINS_FILE: &str = "sync-pins.json";
const ASSET_LEDGER_FILE: &str = "sync-asset-ledger.json";

/// 单条已核实云端对象的台账记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerObject {
    /// 对象内容 SHA-256 十六进制摘要。
    pub hash: String,
    /// 对象字节长度。
    pub size: u64,
    /// 最近核实时间戳（毫秒）。
    #[serde(default)]
    pub updated_at: u64,
}

/// 单个云端同步目录对应的附件台账与限流窗口状态。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderAssetLedger {
    /// 已核实对象表（`cloud_name -> LedgerObject`）。
    #[serde(default)]
    pub objects: BTreeMap<String, LedgerObject>,
    /// 该云端目录对应的节流与 503 限流暂停状态。
    #[serde(default)]
    pub pacing: PacerState,
}

/// 持久化至 `sync-asset-ledger.json` 的多目录附件与限流台账。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetLedgerStore {
    /// 台账格式版本。
    #[serde(default = "default_ledger_version")]
    pub version: u16,
    /// 按 `folder_url` 分桶存储的台账条目。
    #[serde(default)]
    pub folders: BTreeMap<String, FolderAssetLedger>,
}

impl Default for AssetLedgerStore {
    fn default() -> Self {
        Self { version: 1, folders: BTreeMap::new() }
    }
}

/// 完整云同步写入管线的输入参数。
pub struct FullSyncCommitParams<'a> {
    /// WebDAV 目录与认证选项。
    pub opts: &'a WebDavOptions,
    /// WebDAV 根地址（用于逐段 `MKCOL` 子目录链）。
    pub base_url: &'a str,
    /// 相对根地址的同步子目录路径（如 `LitBoard-Rust-Test`）。
    pub relative_folder: &'a str,
    /// 本机配置目录（存放 `sync-history/`、`synced-attachments/` 与台账）。
    pub config_dir: &'a Path,
    /// WebDAV 应用密码（非空时加密同步 `config/litboard-config.enc`）。
    pub password: &'a str,
    /// 本机便携配置载荷。
    pub portable_local: Option<&'a PortableConfigPayload>,
    /// 是否启用节流器真实线程休眠。
    pub sleep_enabled: bool,
    /// 当前 Unix 毫秒时间戳。
    pub now_ms: u64,
}

/// 完整云同步写入管线的执行结果。
#[derive(Debug, Clone)]
pub struct FullSyncCommitResult {
    /// 已回填附件元数据并净化的应用结果。
    pub applied: AppliedSyncPlan,
    /// 附件与快照双向同步报告。
    pub assets: AssetSyncReport,
    /// 若远端便携配置带来更新，返回合并后的新配置。
    pub portable_merged: Option<PortableConfigPayload>,
    /// 是否执行了覆盖前云端与本地历史备份。
    pub backup_created: bool,
}

/// 从配置目录加载上次同步基线 `sync-base.json`（损坏时自动回退 `.bak`）。
pub fn load_sync_base(config_dir: &Path) -> Option<WorkspaceSnapshot> { read_json_with_bak(&config_dir.join(SYNC_BASE_FILE)) }
/// 原子保存同步基线至 `<config_dir>/sync-base.json`。
pub fn save_sync_base(config_dir: &Path, ws: &WorkspaceSnapshot) -> Result<(), SyncError> {
    atomic_write_with_bak(&config_dir.join(SYNC_BASE_FILE), &serde_json::to_vec(ws).map_err(|e| SyncError::InvalidPayload(e.to_string()))?)
}
/// 从配置目录加载本机保留登记表 `sync-pins.json`。
pub fn load_sync_pins(config_dir: &Path) -> PinMap { read_json_with_bak(&config_dir.join(SYNC_PINS_FILE)).unwrap_or_default() }
/// 原子保存本机保留登记表至 `<config_dir>/sync-pins.json`。
pub fn save_sync_pins(config_dir: &Path, pins: &PinMap) -> Result<(), SyncError> {
    atomic_write_with_bak(&config_dir.join(SYNC_PINS_FILE), &serde_json::to_vec(pins).map_err(|e| SyncError::InvalidPayload(e.to_string()))?)
}
/// 从配置目录加载附件与限流台账 `sync-asset-ledger.json`。
pub fn load_asset_ledger(config_dir: &Path) -> AssetLedgerStore { read_json_with_bak(&config_dir.join(ASSET_LEDGER_FILE)).unwrap_or_default() }
/// 原子保存附件与限流台账至 `<config_dir>/sync-asset-ledger.json`。
pub fn save_asset_ledger(config_dir: &Path, store: &AssetLedgerStore) -> Result<(), SyncError> {
    atomic_write_with_bak(&config_dir.join(ASSET_LEDGER_FILE), &serde_json::to_vec(store).map_err(|e| SyncError::InvalidPayload(e.to_string()))?)
}

/// 在台账中登记已成功上传或下载核实的云端对象。
pub fn record_ledger_object(
    store: &mut AssetLedgerStore, folder_url: &str, cloud_name: &str, hash: &str, size: u64, now_ms: u64,
) {
    let bucket = store.folders.entry(normalize_folder_key(folder_url)).or_default();
    bucket.objects.insert(cloud_name.to_owned(), LedgerObject { hash: hash.to_ascii_lowercase(), size, updated_at: now_ms });
}

/// 检查台账是否已证明对象已在云端存在（远端清单明确缺失时不信任台账）。
pub fn has_ledger_proof(
    store: &AssetLedgerStore, folder_url: &str, cloud_name: &str, hash: &str, size: u64,
    known_remote: Option<&BTreeSet<String>>,
) -> bool {
    if known_remote.is_some_and(|set| !set.contains(cloud_name)) { return false; }
    store.folders.get(&normalize_folder_key(folder_url))
        .and_then(|b| b.objects.get(cloud_name))
        .is_some_and(|obj| obj.size == size && obj.hash.eq_ignore_ascii_case(hash))
}

/// 获取指定云端目录持久化的节流器状态。
pub fn get_folder_pacer_state(store: &AssetLedgerStore, folder_url: &str) -> PacerState {
    store.folders.get(&normalize_folder_key(folder_url)).map(|b| b.pacing.clone()).unwrap_or_default()
}

/// 更新指定云端目录的节流器状态。
pub fn set_folder_pacer_state(store: &mut AssetLedgerStore, folder_url: &str, pacing: PacerState) {
    store.folders.entry(normalize_folder_key(folder_url)).or_default().pacing = pacing;
}

/// 入口守卫：若台账中记录的限流恢复时刻尚未到达，直接快速失败避免撞墙。
pub fn assert_not_rate_limited(config_dir: &Path, folder_url: &str, now_ms: u64) -> Result<(), SyncError> {
    let resume_at = get_folder_pacer_state(&load_asset_ledger(config_dir), folder_url).resume_at;
    if resume_at > now_ms {
        let remain = resume_at.saturating_sub(now_ms).div_ceil(1000);
        return Err(SyncError::RateLimited(RateLimitPause {
            reason: format!("坚果云限流窗口恢复中，请约 {remain} 秒后再试"),
            resume_at,
        }));
    }
    Ok(())
}

/// 将 429/503 限流暂停恢复时刻持久化写入 `sync-asset-ledger.json`。
pub fn persist_rate_limit_pause(config_dir: &Path, folder_url: &str, pause: &RateLimitPause) {
    let mut store = load_asset_ledger(config_dir);
    let entry = store.folders.entry(normalize_folder_key(folder_url)).or_default();
    entry.pacing.resume_at = entry.pacing.resume_at.max(pause.resume_at);
    let _ = save_asset_ledger(config_dir, &store);
}

/// 执行完整坚果云同步提交：限流守卫、逐段 MKCOL、备份、附件同步、净化条件写与核读。
pub fn commit_full_sync_to_webdav<T: WebDavTransport>(
    transport: T,
    params: &FullSyncCommitParams<'_>,
    mut applied: AppliedSyncPlan,
    expected_etag: Option<&str>,
) -> Result<FullSyncCommitResult, SyncError> {
    assert_not_rate_limited(params.config_dir, &params.opts.folder_url, params.now_ms)?;
    let mut ledger = load_asset_ledger(params.config_dir);
    let pacer_state = get_folder_pacer_state(&ledger, &params.opts.folder_url);
    let mut paced = PacedTransport::new(transport, WebDavPacer::new(params.opts.pacing, pacer_state))
        .with_sleep_enabled(params.sleep_enabled);
    let res = run_commit_steps(&mut paced, params, &mut applied, expected_etag, &mut ledger);
    set_folder_pacer_state(&mut ledger, &params.opts.folder_url, paced.pacer_state());
    let _ = save_asset_ledger(params.config_dir, &ledger);
    if let Err(SyncError::RateLimited(ref pause)) = res {
        persist_rate_limit_pause(params.config_dir, &params.opts.folder_url, pause);
    }
    res.map(|(assets, portable_merged, backup_created)| FullSyncCommitResult {
        applied, assets, portable_merged, backup_created,
    })
}

/// 执行覆盖前备份、附件双向同步与两阶段净化写回。
fn run_commit_steps<T: WebDavTransport>(
    paced: &mut PacedTransport<T>,
    p: &FullSyncCommitParams<'_>,
    applied: &mut AppliedSyncPlan,
    expected_etag: Option<&str>,
    ledger: &mut AssetLedgerStore,
) -> Result<(AssetSyncReport, Option<PortableConfigPayload>, bool), SyncError> {
    let mut created = BTreeSet::new();
    ensure_remote_folder_chain(paced, p.base_url, p.relative_folder, &p.opts.headers, &mut created)?;
    let baseline = read_remote_library(paced, p.opts)?;
    let backed = if baseline.exists {
        let stamp = format!("{:016}", p.now_ms);
        let _ = backup_cloud_library(paced, p.opts, &baseline, &p.config_dir.join("sync-history"), &stamp)?;
        true
    } else { false };
    let known: Option<BTreeSet<String>> = if baseline.exists {
        walk_remote_assets(paced, p.opts, false, None)?.map(|m| m.into_keys().collect())
    } else { Some(BTreeSet::new()) };
    let mut ctx = AssetSyncContext {
        opts: p.opts, config_dir: p.config_dir, known_remote: known.as_ref(),
        ledger, created_dirs: &mut created, now_ms: p.now_ms,
    };
    let assets = sync_workspace_assets(paced, &mut applied.local_workspace, &mut ctx)?;
    write_verified_envelope(paced, p, applied, &assets.verified_names, known.as_ref(), expected_etag, &baseline)?;
    let portable = match p.portable_local {
        Some(local) if !p.password.is_empty() => sync_portable_config(paced, p.opts, p.password, local, &mut created)?,
        _ => None,
    };
    Ok((assets, portable, backed))
}

/// 净化云端元数据、紧凑 JSON 条件写并立即 `no-cache` 回读校验。
fn write_verified_envelope<T: WebDavTransport>(
    paced: &mut PacedTransport<T>,
    p: &FullSyncCommitParams<'_>,
    applied: &mut AppliedSyncPlan,
    verified_names: &BTreeSet<String>,
    known_remote: Option<&BTreeSet<String>>,
    expected_etag: Option<&str>,
    baseline: &crate::webdav::RemoteLibraryState,
) -> Result<(), SyncError> {
    let pinned = apply_pins_to_workspace(&applied.local_workspace, &applied.pins);
    let sanitized = sanitize_cloud_assets(&pinned, verified_names, known_remote, None);
    let env = create_sync_envelope(&sanitized.workspace);
    let payload = serde_json::to_vec(&env).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let put_etag = expected_etag.or(baseline.etag.as_deref());
    conditional_put(paced, &p.opts.file_url, payload, &p.opts.headers, put_etag, !baseline.exists && put_etag.is_none())?;
    let _ = verify_remote_library_write(paced, p.opts, &sanitized.workspace)?;
    applied.cloud_workspace = sanitized.workspace;
    applied.envelope = env;
    Ok(())
}

/// 原子写文件并维护同目录 `.bak` 副本，兼容 Windows 覆盖语义。
pub fn atomic_write_with_bak(path: &Path, bytes: &[u8]) -> Result<(), SyncError> {
    if let Some(parent) = path.parent() { fs::create_dir_all(parent).map_err(|e| SyncError::Storage(e.to_string()))?; }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("sync.json");
    let tmp = path.with_file_name(format!(".{name}.{}.{stamp}.tmp", std::process::id()));
    let bak = bak_path(path);
    fs::write(&tmp, bytes).map_err(|e| SyncError::Storage(e.to_string()))?;
    if path.exists() { let _ = fs::copy(path, &bak); }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            if bak.exists() { let _ = fs::copy(&bak, path); }
            return Err(SyncError::Storage(format!("原子落盘失败：{err}")));
        }
    }
    Ok(())
}

/// 通过 `.part` -> `.previous` -> 目标路径执行 Windows 安全原子落盘与失败回滚。
pub fn atomic_install_file(target: &Path, bytes: &[u8]) -> Result<(), SyncError> {
    if let Some(parent) = target.parent() { fs::create_dir_all(parent).map_err(|e| SyncError::Storage(e.to_string()))?; }
    let (stamp, pid, base) = (crate::pacer::unix_now_ms(), std::process::id(), target.as_os_str().to_string_lossy());
    let part = PathBuf::from(format!("{base}.part-{pid}-{stamp}"));
    let prev = PathBuf::from(format!("{base}.previous-{pid}-{stamp}"));
    fs::write(&part, bytes).map_err(|e| SyncError::Storage(e.to_string()))?;
    let moved_prev = if target.exists() { fs::rename(target, &prev).map_err(|e| SyncError::Storage(e.to_string()))?; true } else { false };
    if let Err(err) = fs::rename(&part, target) {
        let _ = fs::remove_file(&part);
        if moved_prev { let _ = fs::rename(&prev, target); }
        return Err(SyncError::Storage(format!("附件原子落盘失败：{err}")));
    }
    if moved_prev { let _ = fs::remove_file(&prev); }
    Ok(())
}

/// 读取 JSON 文件，主文件缺失或损坏时自动尝试 `.bak` 备份文件。
fn read_json_with_bak<T: DeserializeOwned>(path: &Path) -> Option<T> {
    if let Ok(bytes) = fs::read(path) && let Ok(parsed) = serde_json::from_slice::<T>(&bytes) { return Some(parsed); }
    fs::read(bak_path(path)).ok().and_then(|bytes| serde_json::from_slice::<T>(&bytes).ok())
}
/// 生成同目录 `.bak` 备份路径。
fn bak_path(path: &Path) -> PathBuf { let mut s = path.as_os_str().to_os_string(); s.push(".bak"); PathBuf::from(s) }
/// 标准化目录 URL 作为台账分桶键。
fn normalize_folder_key(folder_url: &str) -> String { folder_url.trim().trim_end_matches('/').to_owned() }
/// 默认台账版本号。
const fn default_ledger_version() -> u16 { 1 }
