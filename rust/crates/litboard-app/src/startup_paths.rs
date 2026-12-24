//! 桌面和内置 MCP 共用的命令行路径解析与单实例隔离。

use litboard_app::data_bootstrap::{StartupDataPaths, default_user_data_dir, resolve_startup_data_paths_checked};
use std::path::PathBuf;

/// 兼容空格和等号写法，区分缺值与未提供。
pub(super) fn value(args: &[String], flag: &str) -> Result<Option<String>, String> {
    for (index, arg) in args.iter().enumerate().skip(1) {
        let raw = if arg == flag {
            args.get(index + 1).map(String::as_str).unwrap_or_default()
        } else if let Some(raw) = arg.strip_prefix(flag).and_then(|tail| tail.strip_prefix('=')) {
            raw
        } else { continue };
        let raw = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(raw);
        if raw.trim().is_empty() || raw.starts_with("--") {
            return Err(format!("{flag} 缺少有效路径"));
        }
        return Ok(Some(raw.to_owned()));
    }
    Ok(None)
}

/// 显式目录直接绑定，旧用户目录单独解析定位文件。
fn selected(args: &[String]) -> Result<Option<StartupDataPaths>, String> {
    let (cfg, lib) = if let Some(root) = value(args, "--data-dir")? {
        (root.clone(), root)
    } else {
        match (value(args, "--config-dir")?, value(args, "--library-dir")?) {
            (Some(cfg), Some(lib)) => (cfg, lib),
            (Some(dir), None) | (None, Some(dir)) => (dir.clone(), dir),
            (None, None) => return value(args, "--user-data-dir")?.map(|root| {
                resolve_startup_data_paths_checked(&absolute(&root)?)
            }).transpose(),
        }
    };
    Ok(Some(StartupDataPaths {
        bootstrap_dir: PathBuf::new(), config_dir: absolute(&cfg)?, library_dir: absolute(&lib)?,
        legacy_backup_dir: None,
    }))
}

/// 在访问文件前固定相对路径并拒绝受保护目录。
fn absolute(raw: &str) -> Result<PathBuf, String> {
    let path = std::path::absolute(raw).map_err(|e| e.to_string())?;
    litboard_db::validate_research_directory(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// 演示模式独立，桌面入口不读取 MCP 环境覆盖。
pub(super) fn desktop(args: &[String]) -> Result<Option<StartupDataPaths>, String> {
    if args.iter().any(|arg| arg == "--demo") { return Ok(None); }
    if let Some(paths) = selected(args)? { return Ok(Some(paths)); }
    resolve_startup_data_paths_checked(&default_user_data_dir()).map(Some)
}

/// 仅在 MCP 中按显式文件、目录、旧环境、定位文件选择。
pub(super) fn mcp(args: &[String]) -> Result<PathBuf, String> {
    if let Some(db) = value(args, "--db")? {
        let db = std::path::absolute(db).map_err(|e| e.to_string())?;
        litboard_db::research_file_exists(&db).map_err(|e| e.to_string())?;
        return Ok(db);
    }
    let root = if let Some(paths) = selected(args)? {
        paths.library_dir
    } else if let Some(dir) = std::env::var_os("LITBOARD_DATA_DIR")
        .and_then(|raw| raw.into_string().ok()).filter(|s| !s.trim().is_empty()) {
        absolute(dir.trim())?
    } else {
        resolve_startup_data_paths_checked(&default_user_data_dir())?.library_dir
    };
    let db = root.join("litboard.sqlite");
    litboard_db::research_file_exists(&db).map_err(|e| e.to_string())?;
    Ok(db)
}

/// 按实际库目录隔离，统一大小写和已有目录别名。
pub(super) fn domain(paths: Option<&StartupDataPaths>) -> Result<String, String> {
    litboard_app::runner::DesktopInstance::domain(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 隔离旧用户目录与独立库，别名复用同一实例。
    #[test]
    fn desktop_domains_follow_library_identity() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("旧设置");
        let lib = root.path().join("文献库");
        std::fs::create_dir(&old).unwrap();
        litboard_app::data_bootstrap::write_locator_file(&old, &old, &lib).unwrap();
        let old_args = ["app".into(), format!("--user-data-dir=\"{}\"", old.display())];
        let paths = desktop(&old_args).unwrap().unwrap();
        assert_eq!(paths.library_dir, lib);
        let original = domain(Some(&paths)).unwrap();
        let alias = lib.join("..").join("文献库");
        let args = ["app".into(), "--data-dir".into(), alias.to_string_lossy().into_owned()];
        assert_eq!(domain(desktop(&args).unwrap().as_ref()).unwrap(), original);
        #[cfg(windows)]
        {
            let upper = ["app".into(), format!("--data-dir={}", lib.display().to_string().to_uppercase())];
            assert_eq!(domain(desktop(&upper).unwrap().as_ref()).unwrap(), original);
        }
        let other = ["app".into(), format!("--data-dir={}", old.display())];
        assert_ne!(domain(desktop(&other).unwrap().as_ref()).unwrap(), original);
        assert!(desktop(&["app".into(), "--user-data-dir=".into()]).is_err());
    }
}
