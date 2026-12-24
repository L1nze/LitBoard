//! 在源库受保护期间采集有限的 LevelDB 文件，再从内存恢复。
//! 读入依赖 rusty-leveldb 4.0.2，MIT，© 2016 Lewin Bormann。
//! 许可证全文见 <https://docs.rs/crate/rusty-leveldb/4.0.2/source/LICENSE>。

use super::framing::{file_number, live_files};
use rusty_leveldb::{DB, in_memory};
use std::collections::BTreeMap;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_FILES: usize = 128;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const CHANGED: &str = "旧浏览器存储在核验期间发生变化，请退出旧版后重试";
pub(super) type Files = BTreeMap<String, Vec<u8>>;
type Inventory = BTreeMap<String, (u64, SystemTime)>;

/// 只从已确认配置目录读 Chromium 本地存储。
pub(super) fn capture(config: &Path) -> Result<Files, String> {
    let local = child_directory(config, "Local Storage")?;
    let directory = child_directory(&local, "leveldb")?;
    let _guard = browser_guard(&directory)?;
    let before = inventory(&directory)?;
    let mut files = Files::new();
    for (name, &(len, time)) in &before {
        let (meta, bytes) = read_member(&directory.join(name), len)?;
        if stamp(&meta)? != (len, time) { return Err(CHANGED.into()); }
        files.insert(name.clone(), bytes);
    }
    if before != inventory(&directory)? || directory.canonicalize().map_err(message)? != directory {
        return Err(CHANGED.into());
    }
    Ok(files)
}

/// 仅在虚拟文件系统内运行 LevelDB 恢复。
pub(super) fn open(files: &Files) -> Result<DB, String> {
    let selected = live_files(files)?;
    std::panic::catch_unwind(|| recover(files, &selected))
        .map_err(|_| "LevelDB 恢复失败，请使用旧版导出的标记".to_owned())?
}

/// 装载已核验的文件，拒绝创建缺失数据库。
fn recover(files: &Files, selected: &[&str]) -> Result<DB, String> {
    let mut options = in_memory();
    options.create_if_missing = false;
    options.paranoid_checks = true;
    options.write_buffer_size = 2 * MAX_BYTES as usize;
    let root = Path::new("legacy-local-storage");
    for &name in selected {
        let mut out = options.env.open_writable_file(&root.join(name)).map_err(message)?;
        out.write_all(&files[name]).map_err(message)?;
    }
    DB::open(root, options).map_err(message)
}

/// 只允许直接子目录和普通文件。
pub(super) fn checked_metadata(path: &Path) -> Result<Metadata, String> {
    let metadata = fs::symlink_metadata(path).map_err(message)?;
    if metadata.is_symlink() || is_reparse_point(&metadata) {
        return Err("旧存储路径含重解析点或符号链接".into());
    }
    Ok(metadata)
}

/// 禁止跳出预期的 Chromium 目录层级。
fn child_directory(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let path = parent.join(name);
    if !checked_metadata(&path)?.is_dir() || path.canonicalize().map_err(message)? != path {
        return Err("旧浏览器存储路径不在已确认的配置目录内".into());
    }
    Ok(path)
}

/// 枚举常规 LevelDB 文件并限总占用。
fn inventory(directory: &Path) -> Result<Inventory, String> {
    let mut files = Inventory::new();
    let mut total = 0_u64;
    for (index, entry) in fs::read_dir(directory).map_err(message)?.enumerate() {
        if index >= MAX_FILES { return Err("旧浏览器存储文件过多".into()); }
        let entry = entry.map_err(message)?;
        let name = entry.file_name().into_string().map_err(|_| "旧存储文件名不受支持")?;
        if !recognized(&name)? { continue; }
        let meta = checked_metadata(&entry.path())?;
        if !meta.is_file() { return Err("旧存储文件类型无效".into()); }
        total = total.saturating_add(meta.len());
        if total > MAX_BYTES { return Err("旧浏览器存储超过迁移上限".into()); }
        files.insert(name, stamp(&meta)?);
    }
    Ok(files)
}

/// 筛出数据文件，忽略 Chromium 诊断日志。
fn recognized(name: &str) -> Result<bool, String> {
    if name == "CURRENT" { return Ok(true); }
    if let Some(number) = name.strip_prefix("MANIFEST-") { return Ok(file_number(number).is_some()); }
    let Some((stem, suffix)) = name.rsplit_once('.') else { return Ok(false); };
    if file_number(stem).is_none() { return Ok(false); }
    match suffix {
        "ldb" | "log" => Ok(true),
        "sst" => Err("旧浏览器存储使用未核验的 SST 表格式".into()),
        _ => Ok(false),
    }
}

/// 启用 Windows 只读共享并持续持有锁。
#[cfg(windows)]
fn browser_guard(directory: &Path) -> Result<File, String> {
    let path = directory.join("LOCK");
    if !checked_metadata(&path)?.is_file() { return Err("旧浏览器存储锁无效".into()); }
    let file = open_read(&path).map_err(|_| "旧浏览器存储正在使用，请退出旧版后重试")?;
    file.try_lock_shared().map_err(|_| "旧浏览器存储正在使用，请退出旧版后重试")?;
    Ok(file)
}

/// 其他平台等待选取导出的标记。
#[cfg(not(windows))]
fn browser_guard(_: &Path) -> Result<File, String> {
    Err("当前系统无法安全核验 Chromium 文件锁，请使用旧版导出的标记".into())
}

/// 限量读取普通文件并复核读取后的状态。
pub(super) fn read_member(path: &Path, limit: u64) -> Result<(Metadata, Vec<u8>), String> {
    let before = checked_metadata(path)?;
    if !before.is_file() || before.len() > limit { return Err("旧存储文件超限或类型无效".into()); }
    let mut file = open_read(path)?;
    let meta = file.metadata().map_err(message)?;
    if !meta.is_file() || is_reparse_point(&meta) || stamp(&meta)? != stamp(&before)? { return Err(CHANGED.into()); }
    let mut bytes = Vec::new();
    (&mut file).take(limit + 1).read_to_end(&mut bytes).map_err(message)?;
    if bytes.len() as u64 != meta.len() || stamp(&meta)? != stamp(&checked_metadata(path)?)? {
        return Err(CHANGED.into());
    }
    Ok((meta, bytes))
}

/// 拒绝 Windows 写入和删除共享。
fn open_read(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x0020_0000); // READ / OPEN_REPARSE_POINT
    }
    options.open(path).map_err(message)
}

/// 获取一致性比对使用的文件状态。
fn stamp(meta: &Metadata) -> Result<(u64, SystemTime), String> {
    Ok((meta.len(), meta.modified().map_err(message)?))
}

/// 拒绝 Windows 重解析点，包括目录联接。
#[cfg(windows)]
fn is_reparse_point(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

/// 其他平台由符号链接检查覆盖。
#[cfg(not(windows))]
fn is_reparse_point(_: &Metadata) -> bool { false }

/// 将库和 I/O 错误转换为可显示文本。
fn message(error: impl std::fmt::Display) -> String { error.to_string() }
