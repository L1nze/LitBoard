//! 启动数据目录发现、Electron `data-paths.json` 读写与首次 `.pre-rust.bak` 备份。

#[path = "bootstrap_recovery.rs"]
mod recovery;
#[path = "bootstrap_pending.rs"]
mod pending;
pub use pending::{finish_locator_tasks, needs_rebase};
pub use recovery::{import_legacy_library, library_damaged, open_bootstrapped_library, open_confirmed_library,
    recover_corrupt_library, restore_selected};

use crate::cred_vault::atomic_write_bytes;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Electron 路径定位文件名。
pub const LOCATOR_FILE: &str = "data-paths.json";

/// 启动解析得到的数据目录与旧版恢复路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupDataPaths {
    /// 定位文件所在默认引导目录。
    pub bootstrap_dir: PathBuf,
    /// 实际配置与缓存目录。
    pub config_dir: PathBuf,
    /// 实际 SQLite 文献库目录。
    pub library_dir: PathBuf,
    /// 旧版完整备份根目录，仅用于损坏库恢复。
    pub legacy_backup_dir: Option<PathBuf>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLocator {
    config_dir: Option<String>,
    library_dir: Option<String>,
    #[serde(rename = "backupDir")]
    legacy_backup_dir: Option<String>,
}

/// 返回与 Electron `litboard` 一致的默认用户数据目录。
pub fn default_user_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("litboard");
        }
        if let Some(profile) = env::var_os("USERPROFILE") {
            return PathBuf::from(profile).join("AppData").join("Roaming").join("litboard");
        }
        env::temp_dir().join("litboard")
    }
    #[cfg(target_os = "macos")]
    {
        env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir)
            .join("Library")
            .join("Application Support")
            .join("litboard")
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("litboard");
        }
        env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(".config").join("litboard"))
            .unwrap_or_else(|| env::temp_dir().join("litboard"))
    }
}

/// 读取定位文件的兼容解析接口，供历史调用方使用。
pub fn resolve_startup_data_paths(default_dir: &Path) -> StartupDataPaths {
    paths_from_locator(default_dir, read_raw_locator(default_dir))
}

/// 正式启动时拒绝损坏或无效的定位文件，允许尚未建立定位文件的初始目录。
pub fn resolve_startup_data_paths_checked(default_dir: &Path) -> Result<StartupDataPaths, String> {
    let path = default_dir.join(LOCATOR_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound
            && matches!(fs::symlink_metadata(&path), Err(e) if e.kind() == std::io::ErrorKind::NotFound) => {
            return Ok(paths_from_locator(default_dir, RawLocator::default()));
        }
        Err(err) => return Err(format!("读取定位文件失败（{}）：{err}", path.display())),
    };
    parse_checked_locator(default_dir, &path, &bytes)
}

/// 检查旧版当前路径及未完成任务。
fn parse_checked_locator(default_dir: &Path, path: &Path, bytes: &[u8]) -> Result<StartupDataPaths, String> {
    let invalid = |err| format!("定位文件损坏（{}）：{err}", path.display());
    let object: Map<String, Value> = serde_json::from_slice(bytes).map_err(|e| invalid(e.to_string()))?;
    let raw: RawLocator = serde_json::from_slice(bytes).map_err(|e| invalid(e.to_string()))?;
    for (field, value) in [("configDir", &raw.config_dir), ("libraryDir", &raw.library_dir), ("backupDir", &raw.legacy_backup_dir)] {
        if let Some(value) = value.as_deref().filter(|v| !v.trim().is_empty())
            && valid_abs_dir(Some(value)).is_none() {
            return Err(invalid(format!("{field} 必须为绝对路径")));
        }
    }
    let paths = paths_from_locator(default_dir, raw);
    pending::check(&paths, &object).map_err(invalid)?;
    Ok(paths)
}

/// 将合法的绝对目录和旧版可选字段转换为启动路径。
fn paths_from_locator(default_dir: &Path, raw: RawLocator) -> StartupDataPaths {
    let config_dir = valid_abs_dir(raw.config_dir.as_deref()).unwrap_or_else(|| default_dir.to_path_buf());
    let library_dir = valid_abs_dir(raw.library_dir.as_deref()).unwrap_or_else(|| default_dir.to_path_buf());
    StartupDataPaths {
        bootstrap_dir: default_dir.to_path_buf(),
        config_dir,
        library_dir,
        legacy_backup_dir: valid_abs_dir(raw.legacy_backup_dir.as_deref()),
    }
}

/// 保存定位文件并原样保留未知字段。
pub fn write_locator_file(
    bootstrap_dir: &Path,
    config_dir: &Path,
    library_dir: &Path,
) -> Result<(), String> {
    let locator = bootstrap_dir.join(LOCATOR_FILE);
    let mut obj = read_locator_object(&locator)?;
    obj.insert("version".into(), Value::from(1));
    obj.insert("configDir".into(), Value::from(config_dir.to_string_lossy().into_owned()));
    obj.insert("libraryDir".into(), Value::from(library_dir.to_string_lossy().into_owned()));
    let bytes = serde_json::to_vec_pretty(&Value::Object(obj)).map_err(|e| format!("serialize locator: {e}"))?;
    atomic_write_bytes(&locator, &bytes)
}

/// 首次启动前生成一致的安全副本。
pub fn ensure_pre_rust_backup(library_dir: &Path) -> Result<Option<PathBuf>, String> {
    let db_path = library_dir.join("litboard.sqlite");
    let bak_path = library_dir.join("litboard.sqlite.pre-rust.bak");
    if !db_path.is_file() || bak_path.exists() {
        return Ok(None);
    }
    let tmp_path = library_dir.join(format!(".litboard.pre-rust.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp_path);
    if let Err(err) = vacuum_readonly_into(&db_path, &tmp_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("创建首次安全副本失败：{err}"));
    }
    if let Err(err) = fs::rename(&tmp_path, &bak_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("finalize pre-rust backup failed: {err}"));
    }
    Ok(Some(bak_path))
}

/// 以只读连接执行 `VACUUM INTO` 生成 WAL 一致性快照。
fn vacuum_readonly_into(src: &Path, dst: &Path) -> Result<(), String> {
    let conn = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    let target = dst.to_string_lossy().into_owned();
    conn.execute("VACUUM INTO ?1", [&target]).map_err(|e| e.to_string())?;
    Ok(())
}

/// 读取原始定位文件并在缺失或损坏时回退空结构。
fn read_raw_locator(default_dir: &Path) -> RawLocator {
    fs::read_to_string(default_dir.join(LOCATOR_FILE))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// 定位文件损坏时禁止覆盖。
fn read_locator_object(path: &Path) -> Result<Map<String, Value>, String> {
    if !path.try_exists().map_err(|e| e.to_string())? { return Ok(Map::new()); }
    let bytes = fs::read(path).map_err(|e| format!("读取定位文件失败：{e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("定位文件损坏：{e}"))
}

/// 校验非空字符串为绝对路径并展开 Windows 环境变量。
fn valid_abs_dir(raw: Option<&str>) -> Option<PathBuf> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let expanded = expand_env_vars(trimmed);
    let path = PathBuf::from(expanded);
    path.is_absolute().then_some(path)
}

/// 展开 Windows `%VAR%` 环境变量占位符。
fn expand_env_vars(input: &str) -> String {
    if !cfg!(windows) || !input.contains('%') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let key = &after[..end];
        if !key.is_empty() && let Ok(val) = env::var(key) {
            out.push_str(&val);
        } else {
            out.push('%');
            out.push_str(key);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}
