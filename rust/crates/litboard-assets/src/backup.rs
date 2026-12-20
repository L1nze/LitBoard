//! 内容寻址快照备份、校验与恢复（对齐 `electron/backup.js` manifest v2 与 v1 读取兼容）。

use crate::backup_io::{gunzip_file, gzip_file, store_content_object};
use litboard_db::{LibraryDb, quick_check_healthy};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub use crate::backup_io::sha256_file;

const MANIFEST_VERSION: u32 = 2;
const DB_GZ_NAME: &str = "library.sqlite.gz";

/// 快照清单中记录的数据库摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDbMeta {
    /// 压缩库文件名。
    pub file: String,
    /// 压缩文件字节数。
    pub size: u64,
    /// 压缩文件 SHA-256。
    pub sha256: String,
    /// 解压后 SQLite 字节数。
    pub db_size: u64,
    /// 解压后 SQLite SHA-256。
    pub db_sha256: String,
}

/// 快照清单中的单条受管资产记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotAssetEntry {
    /// 所属文献 ID。
    pub paper_id: String,
    /// 资产项 ID。
    pub item_id: String,
    /// 资产文件名。
    pub name: String,
    /// SHA-256 哈希。
    pub hash: String,
    /// 文件字节数。
    pub size: u64,
    /// 对象仓相对路径（`objects/<hh>/<sha256>`）。
    pub archive_path: String,
}

/// 快照清单 `manifest.json`（兼容 v1/v2）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotManifest {
    /// 清单版本号。
    pub version: u32,
    /// 快照唯一标识。
    pub snapshot_id: String,
    /// 创建时间戳（毫秒）。
    pub created_at: i64,
    /// 数据库摘要。
    pub database: SnapshotDbMeta,
    /// 引用的资产清单。
    #[serde(default)]
    pub assets: Vec<SnapshotAssetEntry>,
}

/// 生成同毫秒内不碰撞的唯一快照 ID。
fn unique_snapshot_id(snap_dir: &Path, stamp: i64) -> String {
    let base = format!("snap-{stamp}");
    if !snap_dir.join(&base).exists() && !snap_dir.join(format!(".staging-{base}")).exists() {
        return base;
    }
    let mut seq = 1usize;
    loop {
        let candidate = format!("{base}-{seq:03}");
        if !snap_dir.join(&candidate).exists() && !snap_dir.join(format!(".staging-{candidate}")).exists() {
            return candidate;
        }
        seq += 1;
    }
}

/// 创建完整快照（staging 临时目录校验 → 原子改名发布 → 按 `keep_limit` 轮换与对象回收）。
pub fn create_snapshot(
    db: &LibraryDb,
    backup_root: &Path,
    keep_limit: usize,
) -> Result<SnapshotManifest, String> {
    db.checkpoint_wal().map_err(|e| e.to_string())?;
    let keep = keep_limit.clamp(1, 30);
    let snap_dir = backup_root.join("snapshots");
    let obj_root = backup_root.join("objects");
    fs::create_dir_all(&snap_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&obj_root).map_err(|e| e.to_string())?;

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let snap_id = unique_snapshot_id(&snap_dir, stamp);
    let staging = snap_dir.join(format!(".staging-{snap_id}"));
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    let manifest = match build_staging_snapshot(db, &staging, &obj_root, &snap_id, stamp) {
        Ok(m) => m,
        Err(err) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(err);
        }
    };
    let final_dir = snap_dir.join(&snap_id);
    fs::rename(&staging, &final_dir).map_err(|e| e.to_string())?;
    prune_snapshots(backup_root, keep)?;
    Ok(manifest)
}

/// 在临时 staging 目录内压缩数据库、归档资产并写入 manifest。
fn build_staging_snapshot(
    db: &LibraryDb,
    staging: &Path,
    obj_root: &Path,
    snap_id: &str,
    created_at: i64,
) -> Result<SnapshotManifest, String> {
    let (db_sha256, db_size) = sha256_file(db.path())?;
    let gz_path = staging.join(DB_GZ_NAME);
    gzip_file(db.path(), &gz_path)?;
    let (sha256, size) = sha256_file(&gz_path)?;
    let ws = db.load_state().map_err(|e| e.to_string())?;
    let mut assets = Vec::new();
    for p in ws.papers.iter().filter(|p| p.deleted_at.is_none()) {
        for att in &p.attachments {
            if att.path.is_empty() || !Path::new(&att.path).is_file() {
                continue;
            }
            let (hash, fsize) = sha256_file(Path::new(&att.path))?;
            let rel = format!("objects/{}/{hash}", &hash[..2]);
            store_content_object(Path::new(&att.path), &obj_root.join(&hash[..2]).join(&hash))?;
            assets.push(SnapshotAssetEntry {
                paper_id: p.id.as_str().to_owned(), item_id: att.id.as_str().to_owned(),
                name: att.file_name.clone(), hash, size: fsize, archive_path: rel,
            });
        }
    }
    let manifest = SnapshotManifest {
        version: MANIFEST_VERSION, snapshot_id: snap_id.to_owned(), created_at,
        database: SnapshotDbMeta { file: DB_GZ_NAME.into(), size, sha256, db_size, db_sha256 },
        assets,
    };
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    fs::write(staging.join("manifest.json"), text).map_err(|e| e.to_string())?;
    Ok(manifest)
}

/// 仅读 manifest 列出已有快照（按时间与快照 ID 稳定降序，避免同毫秒乱序）。
pub fn list_snapshots(backup_root: &Path) -> Result<Vec<SnapshotManifest>, String> {
    let snap_dir = backup_root.join("snapshots");
    if !snap_dir.exists() {
        return Ok(Vec::new());
    }
    let mut list = Vec::new();
    for entry in fs::read_dir(&snap_dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".staging-") || !entry.path().is_dir() {
            continue;
        }
        let manifest_path = entry.path().join("manifest.json");
        if let Ok(text) = fs::read_to_string(&manifest_path)
            && let Ok(m) = serde_json::from_str::<SnapshotManifest>(&text)
        {
            list.push(m);
        }
    }
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.snapshot_id.cmp(&a.snapshot_id)));
    Ok(list)
}

/// 校验快照 ID 为单段安全文件名，防路径穿越。
fn validate_snapshot_id(snapshot_id: &str) -> Result<(), String> {
    if snapshot_id.is_empty()
        || snapshot_id.contains('/')
        || snapshot_id.contains('\\')
        || snapshot_id.contains("..")
    {
        return Err(format!("invalid snapshot id: {snapshot_id}"));
    }
    Ok(())
}

/// 深度校验指定快照的压缩包、解压后 SQLite 完整性及全部引用资产哈希。
pub fn verify_snapshot(backup_root: &Path, snapshot_id: &str) -> Result<SnapshotManifest, String> {
    validate_snapshot_id(snapshot_id)?;
    let dir = backup_root.join("snapshots").join(snapshot_id);
    let manifest: SnapshotManifest = serde_json::from_str(
        &fs::read_to_string(dir.join("manifest.json")).map_err(|e| e.to_string())?,
    ).map_err(|e| e.to_string())?;
    let gz_path = dir.join(&manifest.database.file);
    let (gz_hash, _) = sha256_file(&gz_path)?;
    if gz_hash != manifest.database.sha256 {
        return Err("snapshot gzip sha256 mismatch".into());
    }
    let probe_db = dir.join(".verify-probe.sqlite");
    gunzip_file(&gz_path, &probe_db)?;
    let (raw_hash, _) = sha256_file(&probe_db)?;
    let healthy = quick_check_healthy(&probe_db);
    let _ = fs::remove_file(&probe_db);
    if raw_hash != manifest.database.db_sha256 || !healthy {
        return Err("snapshot sqlite integrity check failed".into());
    }
    for asset in &manifest.assets {
        let obj = backup_root.join(&asset.archive_path);
        let (h, _) = sha256_file(&obj)?;
        if h != asset.hash {
            return Err(format!("snapshot asset hash mismatch: {}", asset.name));
        }
    }
    Ok(manifest)
}

/// 为 `.corrupt-*` 归档生成不碰撞的时间戳标记，避免同毫秒恢复冲突。
fn unique_corrupt_tag(target_library_dir: &Path) -> String {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let mut seq = 0usize;
    loop {
        let tag = if seq == 0 { stamp.to_string() } else { format!("{stamp}-{seq}") };
        let collision = ["", "-wal", "-shm"]
            .iter()
            .any(|s| target_library_dir.join(format!("litboard.sqlite.corrupt-{tag}{s}")).exists());
        if !collision {
            return tag;
        }
        seq += 1;
    }
}

/// 恢复指定快照：深度校验 → 临时解压核验 → 原库及 WAL/SHM 改名 `*.corrupt-*` → 原子切换与资产还原。
pub fn restore_snapshot(
    backup_root: &Path,
    snapshot_id: &str,
    target_library_dir: &Path,
    target_config_dir: &Path,
) -> Result<PathBuf, String> {
    let manifest = verify_snapshot(backup_root, snapshot_id)?;
    fs::create_dir_all(target_library_dir).map_err(|e| e.to_string())?;
    let db_file = target_library_dir.join("litboard.sqlite");
    let gz_path = backup_root.join("snapshots").join(snapshot_id).join(&manifest.database.file);
    let tmp_db = target_library_dir.join(".restore-tmp.sqlite");
    gunzip_file(&gz_path, &tmp_db)?;
    if !quick_check_healthy(&tmp_db) {
        let _ = fs::remove_file(&tmp_db);
        return Err("restored sqlite failed quick_check".into());
    }
    let tag = unique_corrupt_tag(target_library_dir);
    for suffix in ["", "-wal", "-shm"] {
        let existing = target_library_dir.join(format!("litboard.sqlite{suffix}"));
        if existing.exists() {
            let preserved = target_library_dir.join(format!("litboard.sqlite.corrupt-{tag}{suffix}"));
            fs::rename(&existing, &preserved).map_err(|e| e.to_string())?;
        }
    }
    fs::rename(&tmp_db, &db_file).map_err(|e| e.to_string())?;
    restore_manifest_assets(backup_root, snapshot_id, &manifest.assets, target_config_dir)?;
    Ok(db_file)
}

/// 还原快照资产到 `restored-assets/<snapshot_id>/`（同名异哈希自动带 `item_id` 防覆盖）。
fn restore_manifest_assets(
    backup_root: &Path,
    snapshot_id: &str,
    assets: &[SnapshotAssetEntry],
    target_config_dir: &Path,
) -> Result<(), String> {
    if assets.is_empty() {
        return Ok(());
    }
    let restored_dir = target_config_dir.join("restored-assets").join(snapshot_id);
    fs::create_dir_all(&restored_dir).map_err(|e| e.to_string())?;
    for asset in assets {
        let safe_name = Path::new(&asset.name)
            .file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty()).unwrap_or("asset.bin");
        let src = backup_root.join(&asset.archive_path);
        let mut dst = restored_dir.join(safe_name);
        if dst.exists() && sha256_file(&dst).map(|(h, _)| h != asset.hash).unwrap_or(true) {
            dst = restored_dir.join(format!("{}-{safe_name}", asset.item_id));
        }
        fs::copy(&src, &dst).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 按保留份数上限清理旧快照并回收不再被引用的对象仓文件。
fn prune_snapshots(backup_root: &Path, keep: usize) -> Result<(), String> {
    let list = list_snapshots(backup_root)?;
    for stale in list.iter().skip(keep) {
        let _ = fs::remove_dir_all(backup_root.join("snapshots").join(&stale.snapshot_id));
    }
    let live_hashes: HashSet<String> = list.iter().take(keep)
        .flat_map(|m| m.assets.iter().map(|a| a.hash.clone())).collect();
    let obj_root = backup_root.join("objects");
    if let Ok(buckets) = fs::read_dir(&obj_root) {
        for b in buckets.flatten() {
            if let Ok(files) = fs::read_dir(b.path()) {
                for f in files.flatten() {
                    let name = f.file_name().to_string_lossy().into_owned();
                    if !live_hashes.contains(&name) {
                        let _ = fs::remove_file(f.path());
                    }
                }
            }
        }
    }
    Ok(())
}
