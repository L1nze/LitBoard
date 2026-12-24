//! 自动读附件前限制到实际受管目录，拒绝外部路径、网络路径及链接。
use std::fs::{File, Metadata, OpenOptions};
use std::path::{Component, Path, PathBuf, Prefix};

/// 先用纯路径判断范围，避免对备份指定的陌生路径探测文件系统。
pub(crate) fn managed_root(path: &Path, config: &Path, library: &Path) -> Option<PathBuf> {
    if !local_absolute(path) { return None; }
    let roots = [
        config.join("synced-attachments").join("items"), config.join("attachments"),
        library.join("synced-attachments").join("items"), library.join("attachments"),
        library.join("bridge_pdfs"), library.join("pdfs"),
        config.join("restored-assets"), library.join("restored-assets"),
        config.join("open-access-pdf"), library.join("open-access-pdf"),
        config.join("zotero-migrated-attachments"), library.join("zotero-migrated-attachments"),
    ];
    roots.into_iter().find(|root| local_absolute(root) && within(path, root))
}

/// 接受本地磁盘绝对路径，本机 Windows 长路径形式仍需是本地磁盘。
pub(crate) fn local_absolute(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|part| match part {
        Component::ParentDir => true,
        Component::Prefix(prefix) => !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        Component::Normal(name) if litboard_assets::paths::skip_moved_entry(name,false) => true,
        Component::Normal(name) if cfg!(windows) => {
            let text = name.to_string_lossy();
            text.contains(':') || text.ends_with(['.', ' '])
        }
        _ => false,
    })
}

/// 统一Windows路径分隔符、大小写及长路径前缀。
#[cfg(windows)]
fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    text.strip_prefix("\\\\?\\").unwrap_or(&text).to_ascii_lowercase()
}

/// 按平台路径规则判断两个路径是否一致。
pub(super) fn same_path(a: &Path, b: &Path) -> bool {
    #[cfg(windows)] { path_key(a) == path_key(b) }
    #[cfg(not(windows))] { a == b }
}

/// 判断文件路径是否位于指定目录内部。
fn within(path: &Path, root: &Path) -> bool {
    #[cfg(windows)] {
        let prefix = path_key(root);
        path_key(path).strip_prefix(&prefix).is_some_and(|suffix| suffix.starts_with('\\') && suffix.len() > 1)
    }
    #[cfg(not(windows))] { path != root && path.starts_with(root) }
}

/// 与已打开文件再次匹配，保持 Windows 只读共享锁直到提交结束。
pub(crate) fn open_managed(path: &Path, root: &Path) -> Option<File> {
    if !safe_regular(path, root) { return None; }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)] {
        use std::os::windows::fs::OpenOptionsExt;
        // 禁止同时写入/删除，打开重解析点本身以便再次拒绝。
        options.share_mode(1).custom_flags(0x00200000);
    }
    let file = options.open(path).ok()?;
    let opened = file.metadata().ok()?;
    if !regular(&opened, true) || !safe_regular(path, root) { return None; }
    let current = path.symlink_metadata().ok()?;
    if !same_file(&opened, &current) { return None; }
    Some(file)
}

/// 确认附件在受管目录内且路径各级均为安全实体。
pub(super) fn safe_regular(path: &Path, root: &Path) -> bool {
    if !local_absolute(path) || !local_absolute(root) || !within(path, root) { return false; }
    let ancestors: Vec<_> = path.ancestors().filter(|p| p.is_absolute()).collect();
    #[cfg(windows)]
    if !ancestors.last().is_some_and(|drive| local_disk_root(drive)) { return false; }
    if !ancestors.into_iter().rev().all(|item| item.symlink_metadata().is_ok_and(|meta| regular(&meta, item == path))) { return false; }
    let (Ok(resolved), Ok(resolved_root)) = (path.canonicalize(), root.canonicalize()) else { return false };
    local_absolute(&resolved) && local_absolute(&resolved_root) && within(&resolved, &resolved_root)
}

/// 检查规范化后的根路径是否属于本地磁盘。
#[cfg(windows)]
fn local_disk_root(root: &Path) -> bool {
    root.canonicalize().is_ok_and(|resolved| matches!(resolved.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))))
}

/// 检查文件或目录类型，排除链接和重解析点。
fn regular(meta: &Metadata, file: bool) -> bool {
    if meta.file_type().is_symlink() { return false; }
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return false; }
    }
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        if file && meta.nlink() > 1 { return false; }
    }
    if file { meta.is_file() } else { meta.is_dir() }
}

/// 用文件身份比较打开前后路径归属，避免同名替换。
pub(super) fn same_file(a: &Metadata, b: &Metadata) -> bool {
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        a.dev() == b.dev() && a.ino() == b.ino()
    }
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        a.creation_time() == b.creation_time() && a.file_size() == b.file_size() && a.last_write_time() == b.last_write_time()
    }
    #[cfg(not(any(unix, windows)))] { a.created().ok() == b.created().ok() && a.len() == b.len() }
}
