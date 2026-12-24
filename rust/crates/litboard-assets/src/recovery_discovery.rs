//! 仅供恢复使用的快照发现和本地备份识别。

use super::*;

/// 遍历可读清单，跳过损坏项，保持轮换检查严格。
pub fn recovery_snapshots(root: &Path) -> Result<Vec<SnapshotManifest>, String> {
    let dir = root.join("snapshots");
    if !dir.try_exists().map_err(error)? { return Ok(Vec::new()); }
    let mut list = Vec::new();
    for entry in fs::read_dir(dir).map_err(error)?.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) { continue; }
        let Ok(name) = entry.file_name().into_string() else { continue };
        if let Ok(manifest) = load_manifest(&entry.path(), &name) {
            list.push(manifest);
        }
    }
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.snapshot_id.cmp(&a.snapshot_id)));
    Ok(list)
}

/// 仅接受 LitBoard 生成的历史库文件名。
pub fn is_database_backup(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if matches!(name.as_str(), "litboard.sqlite.bak" | "litboard.sqlite.pre-rust.bak") { return true; }
    let Some(label) = name.strip_prefix("litboard.sqlite.pre-").and_then(|s| s.strip_suffix(".bak")) else {
        return false;
    };
    if let Some(version) = label.strip_prefix('v') {
        return !version.is_empty() && version.bytes().all(|byte| byte.is_ascii_digit());
    }
    label.strip_prefix("path-change-").is_some_and(|stamp| !stamp.is_empty()
        && stamp.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b't' | b'z' | b'_')))
}

/// 按修改时间从新到旧列出普通备份文件。
pub fn database_backups(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(error)? {
        let entry = entry.map_err(error)?;
        if !is_database_backup(&entry.file_name().to_string_lossy()) { continue; }
        let meta = entry.path().symlink_metadata().map_err(error)?;
        if meta.is_file() { files.push((meta.modified().ok(), entry.path())); }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    Ok(files.into_iter().map(|(_, path)| path).collect())
}
