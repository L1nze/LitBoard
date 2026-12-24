//! 文献文件目标校验、内容比较和同目录原子发布。

use litboard_ui::ExportFormat;
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Component, Path, Prefix};

/// 依据导出格式约束文件扩展名。
pub(crate) fn extension(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Bibtex => "bib",
        ExportFormat::Ris => "ris",
        ExportFormat::Csv => "csv",
        ExportFormat::CslJson | ExportFormat::JsonBackup => "json",
    }
}

/// 拒绝非本地目标、目录穿越及受保护配置文件。
fn validate(path: &Path, format: ExportFormat) -> Result<(), String> {
    let local = path.is_absolute() && path.components().all(|c| match c {
        Component::ParentDir => false,
        Component::Prefix(p) => matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        Component::Normal(name) if cfg!(windows) => {
            let text = name.to_string_lossy();
            !text.contains(':') && !text.ends_with(['.', ' '])
        }
        _ => true,
    });
    let suffix = extension(format);
    if !local || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(suffix)) {
        return Err(format!("请选择本地绝对路径，文件名须以 .{suffix} 结尾"));
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    if matches!(name.as_str(), "settings.json" | "data-paths.json" | "library.v1.json" | "integrations.json" | "credentials.json") {
        return Err("不能覆盖应用配置或文献库".into());
    }
    Ok(())
}

/// 检查各级路径，排除链接和重解析点。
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

/// 读取目标身份，要求父目录已经存在。
fn inspect(path: &Path) -> Result<Option<Metadata>, String> {
    let parents: Vec<_> = path.ancestors().skip(1).collect();
    for parent in parents.into_iter().rev() {
        let meta = parent.symlink_metadata().map_err(|e| e.to_string())?;
        if !regular(&meta, false) { return Err("导出目录包含链接或无效路径".into()); }
    }
    match path.symlink_metadata() {
        Ok(meta) if regular(&meta, true) => Ok(Some(meta)),
        Ok(_) => Err("目标不是普通文件或存在链接".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// 检查准备期间目标是否被替换或编辑。
fn unchanged(before: &Metadata, after: &Metadata) -> bool {
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev() || before.ino() != after.ino() { return false; }
    }
    before.len() == after.len() && before.modified().ok() == after.modified().ok()
        && before.created().ok() == after.created().ok()
}

/// 分块比较，避免为旧文件分配等量内存。
fn identical(path: &Path, meta: &Metadata, bytes: &[u8]) -> io::Result<bool> {
    if meta.len() != bytes.len() as u64 { return Ok(false); }
    let mut input = File::open(path)?;
    let mut buffer = [0; 8192];
    for chunk in bytes.chunks(buffer.len()) {
        input.read_exact(&mut buffer[..chunk.len()])?;
        if chunk != &buffer[..chunk.len()] { return Ok(false); }
    }
    Ok(true)
}

/// 保存前复核目标，新增文件采用独占发布。
pub(crate) fn publish(path: &Path, format: ExportFormat, bytes: &[u8], current: impl FnOnce() -> bool) -> Result<bool, String> {
    validate(path, format)?;
    let prior = inspect(path)?;
    if let Some(meta) = &prior {
        if identical(path, meta, bytes).map_err(|e| e.to_string())? { return Ok(false); }
        if meta.permissions().readonly() { return Err("目标文件只读".into()); }
    }
    let parent = path.parent().ok_or("缺少导出目录")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(bytes).and_then(|_| temp.as_file().sync_all()).map_err(|e| e.to_string())?;
    let latest = inspect(path)?;
    if !current() { return Err("导出请求已过期".into()); }
    match (prior, latest) {
        (None, None) => temp.persist_noclobber(path),
        (Some(a), Some(b)) if unchanged(&a, &b) => temp.persist(path),
        _ => return Err("目标文件已变化，请重新选择".into()),
    }.map_err(|e| e.to_string())?;
    Ok(true)
}

/// 自动同步文件仅由自动同步和立即导出维护。
pub(crate) fn conflicts(path: &Path, configured: &str) -> bool {
    let other = Path::new(configured.trim());
    if other.as_os_str().is_empty() { return false; }
    if path == other { return true; }
    if let (Ok(a), Ok(b)) = (path.canonicalize(), other.canonicalize()) { return a == b; }
    cfg!(windows) && path.to_string_lossy().eq_ignore_ascii_case(&other.to_string_lossy())
}
