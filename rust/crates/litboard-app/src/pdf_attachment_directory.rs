//! 本地目录型附件的限量、安全受管复制。

use crate::pdf_direct_import::{sanitize_item_dir_name, sha256_hex};
use litboard_sync::snapshot_zip::{MAX_SNAPSHOT_FILES, MAX_SNAPSHOT_UNPACK_BYTES, pack_snapshot_dir};
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

/// 拒绝重解析点、符号链接及非普通文件。
pub(super) fn safe_metadata(path: &Path) -> Result<Metadata, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return Err("目录附件不接受链接或重解析点".into()); }
    }
    if meta.file_type().is_symlink() || !(meta.is_file() || meta.is_dir()) {
        return Err("目录附件不接受链接或特殊文件".into());
    }
    Ok(meta)
}

/// 检查整个路径，阻止缓存及上级目录跳转。
fn safe_path(path: &Path, allow_missing: bool) -> Result<(), String> {
    if !path.is_absolute() || path.components().any(|part| match part {
        Component::ParentDir => true,
        Component::Normal(name) => [".ai_cache", ".ai-cache", ".cache", "__pycache__"].iter().any(|cache| name.eq_ignore_ascii_case(cache)),
        _ => false,
    }) { return Err("目录附件路径非法或位于缓存目录".into()); }
    for ancestor in path.ancestors().filter(|p| p.file_name().is_some()) {
        if allow_missing && fs::symlink_metadata(ancestor).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) { continue; }
        safe_metadata(ancestor)?;
    }
    Ok(())
}

/// 拒绝不能安全同步的目录内文件名。
fn safe_name(name: &str) -> Result<(), String> {
    if name.trim() != name || name.ends_with('.') || name.contains(['\\', '/', ':', '<', '>', '|', '?', '*', '"'])
        || name.to_ascii_lowercase().ends_with(".lnk") || name.chars().any(char::is_control) || device_name(name) {
        return Err("目录附件含非法名称或快捷方式".into());
    }
    litboard_sync::validate_zip_rel_path(name).map_err(|e| e.to_string())?;
    Ok(())
}

/// 拒绝Windows设备保留名，避免跨设备路径歧义。
fn device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.get(3..).is_some_and(|suffix| matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
}

#[derive(Default)]
struct CopyBudget {
    entries: usize,
    bytes: u64,
}

impl CopyBudget {
    /// 采用现有快照同步的体积与文件数限制。
    fn add(&mut self, size: u64) -> Result<(), String> {
        self.entries += 1;
        self.bytes = self.bytes.saturating_add(size);
        if self.entries > MAX_SNAPSHOT_FILES || self.bytes > MAX_SNAPSHOT_UNPACK_BYTES {
            return Err("目录附件超出 2000 项或 256 MiB 上限".into());
        }
        Ok(())
    }
}

/// 检查源树，限制规模后复制每个普通目录项。
fn copy_tree(src: &Path, dst: Option<&Path>, root: &Path, depth: usize, budget: &mut CopyBudget) -> Result<(), String> {
    if depth > 48 { return Err("目录附件层级过深（超过 48 层）".into()); }
    safe_path(src, false)?;
    if let Some(dst) = dst { safe_path(dst, false)?; }
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        safe_name(name.to_str().ok_or("目录附件名称编码无效")?)?;
        let path = entry.path();
        safe_path(&path, false)?;
        let meta = safe_metadata(&path)?;
        let target = dst.map(|dir| dir.join(name));
        if !path.canonicalize().map_err(|e| e.to_string())?.starts_with(root) {
            return Err("目录附件来源超出选定目录".into());
        }
        budget.add(meta.len() * u64::from(meta.is_file()))?;
        if meta.is_dir() {
            if let Some(target) = &target { fs::create_dir(target).map_err(|e| e.to_string())?; }
            copy_tree(&path, target.as_deref(), root, depth + 1, budget)?;
        } else if let Some(target) = &target {
            copy_file(&path, target, meta.len())?;
        }
    }
    Ok(())
}

/// 独占创建目标，拒绝复制过程中增长的文件。
fn copy_file(src: &Path, dst: &Path, size: u64) -> Result<(), String> {
    safe_path(src, false)?;
    safe_path(dst.parent().ok_or("缺少受管目录")?, false)?;
    let source = open_source_file(src)?;
    safe_path(src, false)?;
    let mut target = File::create_new(dst).map_err(|e| e.to_string())?;
    let copied = io::copy(&mut source.take(size.saturating_add(1)), &mut target).map_err(|e| e.to_string())?;
    if copied != size { return Err("目录附件源文件在复制期间变化".into()); }
    safe_path(src, false)?;
    Ok(())
}

/// 打开普通源文件，Windows拒绝末端重解析点。
fn open_source_file(src: &Path) -> Result<File, String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000).share_mode(1); // FILE_FLAG_OPEN_REPARSE_POINT | FILE_SHARE_READ
    }
    let source = options.open(src).map_err(|e| e.to_string())?;
    let meta = source.metadata().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return Err("目录附件源文件是链接".into()); }
    }
    if !meta.is_file() { return Err("目录附件源文件已变化".into()); }
    Ok(source)
}

/// 独占创建新受管目录，失败则移除本次副本。
pub(super) fn store_directory(config: &Path, paper: &str, id: &str, src: &Path) -> Result<(PathBuf, String), String> {
    safe_path(src, false)?;
    if !safe_metadata(src)?.is_dir() { return Err("目录附件来源不是普通目录".into()); }
    let root = src.canonicalize().map_err(|e| e.to_string())?;
    safe_path(config, false)?;
    let relative = Path::new("synced-attachments/items").join(sanitize_item_dir_name(paper));
    let item = config.join(&relative);
    safe_path(&item, true)?;
    if config.canonicalize().map_err(|e| e.to_string())?.join(relative).starts_with(&root) {
        return Err("目录附件来源包含目标受管目录".into());
    }
    fs::create_dir_all(&item).map_err(|e| e.to_string())?;
    safe_path(&item, false)?;
    let target = item.join(format!("z{}", &sha256_hex(id.as_bytes())[..16]));
    fs::create_dir(&target).map_err(|e| e.to_string())?;
    let result = copy_tree(&root, Some(&target), &root, 0, &mut CopyBudget::default())
        .and_then(|()| pack_snapshot_dir(&target).map_err(|e| e.to_string()))
        .map(|bytes| (target.clone(), sha256_hex(&bytes)));
    if let Err(error) = &result && let Err(cleanup) = fs::remove_dir_all(&target) {
        return Err(format!("{error}；清理目录副本失败：{cleanup}"));
    }
    result
}

/// 核验既有受管目录的当前实际内容。
pub(super) fn managed_directory_matches(config: &Path, paper: &str, path: &Path, hash: &str) -> bool {
    let item = config.join("synced-attachments/items").join(sanitize_item_dir_name(paper));
    if safe_path(&item, false).is_err() || safe_path(path, false).is_err()
        || !safe_metadata(path).is_ok_and(|meta| meta.is_dir()) { return false; }
    let (Ok(parent), Ok(root)) = (item.canonicalize(), path.canonicalize()) else { return false; };
    root.parent() == Some(parent.as_path())
        && copy_tree(&root, None, &root, 0, &mut CopyBudget::default()).is_ok()
        && pack_snapshot_dir(&root).is_ok_and(|bytes| sha256_hex(&bytes) == hash)
}
