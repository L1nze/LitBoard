//! 内容寻址快照、严格清单加载与安全回收。

use crate::backup_io::{gunzip_file, gzip_file, store_content_object};
use litboard_db::{LibraryDb, quick_check_healthy};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "manifest_time.rs"]
mod manifest_time;
#[path = "archive.rs"]
mod archive;
#[path = "restore.rs"]
mod restore;
#[path = "recovery_discovery.rs"]
mod recovery_discovery;

pub use recovery_discovery::{database_backups, is_database_backup, recovery_snapshots};

pub use crate::backup_io::sha256_file;
pub use restore::{install_database, restore_snapshot, restore_snapshot_with, verify_snapshot};

const DB_GZ_NAME: &str = "library.sqlite.gz";

/// 快照中的数据库摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotDbMeta {
    /// 压缩库文件名。
    pub file: String,
    /// 压缩文件字节数。
    pub size: u64,
    /// 压缩文件摘要。
    pub sha256: String,
    /// 原库字节数。
    pub db_size: u64,
    /// 原库摘要。
    #[serde(default)]
    pub db_sha256: String,
}

/// 快照中的单个文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotAssetEntry {
    /// 所属文献。
    pub paper_id: String,
    /// 资产标识。
    pub item_id: String,
    /// 原始文件名。
    pub name: String,
    /// 内容摘要。
    pub hash: String,
    /// 文件长度。
    pub size: u64,
    /// 归档路径，不作为对象仓读取地址。
    pub archive_path: String,
    /// 资产所属实体类型。
    #[serde(default)]
    pub kind: String,
    /// 具体附件类型。
    #[serde(default)]
    pub sub_kind: String,
    /// 网页快照目录内的相对文件名。
    #[serde(default)]
    pub rel_path: String,
    /// 所属笔记。
    #[serde(default)]
    pub note_id: String,
    /// 笔记图片下标。
    #[serde(default)]
    pub asset_index: Option<usize>,
}

/// 可兼容两代备份的清单。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotManifest {
    /// 清单版本号。
    pub version: u32,
    /// 快照唯一标识。
    pub snapshot_id: String,
    /// 创建时间，序列化统一使用毫秒。
    #[serde(deserialize_with = "manifest_time::deserialize")]
    pub created_at: i64,
    /// 数据库摘要。
    pub database: SnapshotDbMeta,
    /// 引用清单，缺失时禁止回收。
    pub assets: Vec<SnapshotAssetEntry>,
}

/// 统一转换读写错误。
fn error(e: impl ToString) -> String { e.to_string() }

/// 拒绝含路径分隔符和特殊目录名的标识。
fn component(id: &str) -> Result<(), String> {
    if id.is_empty() || id.ends_with(['.', ' ']) || id.contains(['/', '\\', ':', '\0']) || id.contains("..") {
        return Err(format!("无效的快照路径：{id}"));
    }
    Ok(())
}

/// 校验对象哈希，禁止用任意路径读取文件。
fn valid_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// 对象仓按内容寻址，与清单归档路径无关。
fn object(root: &Path, hash: &str) -> PathBuf { root.join("objects").join(&hash[..2]).join(hash) }

/// 读取并验证一份清单，错误带完整路径。
fn load_manifest(dir: &Path, id: &str) -> Result<SnapshotManifest, String> {
    component(id)?;
    let file = dir.join("manifest.json");
    let failure = |reason: String| format!("读取 {} 失败：{reason}，已停止快照清理", file.display());
    let raw = fs::read(&file).map_err(|e| failure(error(e)))?;
    let m: SnapshotManifest = serde_json::from_slice(&raw).map_err(|e| failure(error(e)))?;
    if !matches!(m.version, 1 | 2) || m.snapshot_id != id || m.database.file != DB_GZ_NAME
        || !valid_digest(&m.database.sha256) || !(valid_digest(&m.database.db_sha256)
            || (m.version == 1 && m.database.db_sha256.is_empty()))
        || m.assets.iter().any(|a| !valid_digest(&a.hash)) {
        return Err(failure("版本、标识或摘要无效".into()));
    }
    Ok(m)
}

/// 任一清单不完整时拒绝返回部分列表。
pub fn list_snapshots(root: &Path) -> Result<Vec<SnapshotManifest>, String> {
    let dir = root.join("snapshots");
    if !dir.try_exists().map_err(error)? { return Ok(Vec::new()); }
    let mut list = Vec::new();
    for entry in fs::read_dir(dir).map_err(error)? {
        let entry = entry.map_err(error)?;
        let kind = entry.file_type().map_err(error)?;
        if kind.is_symlink() { return Err("备份目录含链接，已停止快照清理".into()); }
        if !kind.is_dir() { continue; }
        let name = entry.file_name().into_string().map_err(|_| "快照目录编码无效")?;
        list.push(load_manifest(&entry.path(), &name)?);
    }
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.snapshot_id.cmp(&a.snapshot_id)));
    Ok(list)
}

/// 串行创建快照并在完整预检后回收对象。
pub fn create_snapshot(db: &LibraryDb, root: &Path, keep_limit: usize) -> Result<SnapshotManifest, String> {
    let dir = root.join("snapshots");
    fs::create_dir_all(&dir).map_err(error)?;
    let lock = fs::File::options().write(true).create(true).truncate(false).open(root.join(".backup.lock")).map_err(error)?;
    lock.try_lock().map_err(|e| format!("备份正在运行：{e}"))?;
    list_snapshots(root)?;
    fs::create_dir_all(root.join("objects")).map_err(error)?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_err(error)?;
    let id = format!("snap-{}", stamp.as_nanos());
    let tmp = root.join(format!(".staging-{id}"));
    fs::create_dir(&tmp).map_err(error)?;
    let result = archive::build(db, root, &tmp, &id, stamp.as_millis() as i64)
        .and_then(|m| fs::rename(&tmp, dir.join(&id)).map(|_| m).map_err(error));
    if result.is_err() { let _ = fs::remove_dir_all(&tmp); }
    let manifest = result?;
    prune_snapshots(root, keep_limit.clamp(1, 100))?;
    Ok(manifest)
}

/// 清理前读取全部清单，删除后重新确认引用。
fn prune_snapshots(root: &Path, keep: usize) -> Result<(), String> {
    let snapshots = list_snapshots(root)?;
    for stale in snapshots.iter().skip(keep) {
        fs::remove_dir_all(root.join("snapshots").join(&stale.snapshot_id)).map_err(error)?;
    }
    let live: HashSet<_> = list_snapshots(root)?.into_iter().flat_map(|m| m.assets).map(|a| a.hash).collect();
    for bucket in fs::read_dir(root.join("objects")).map_err(error)? {
        let bucket = bucket.map_err(error)?;
        if !bucket.file_type().map_err(error)?.is_dir() { continue; }
        for entry in fs::read_dir(bucket.path()).map_err(error)? {
            let entry = entry.map_err(error)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if valid_digest(&name) && !live.contains(&name) && entry.file_type().map_err(error)?.is_file() {
                fs::remove_file(entry.path()).map_err(error)?;
            }
        }
    }
    Ok(())
}
