//! 保护损坏或读取失败的配置，兼容旧设置缺省值。

use super::AppSettings;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// 区分首次启动与读盘失败。
pub(super) fn read_settings(path: &Path) -> Result<Option<AppSettings>, String> {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("设置读取失败：{err}")),
    };
    let invalid = "设置文件损坏，请修复后重启";
    let value: serde_json::Value = serde_json::from_slice(&raw).map_err(|_| invalid)?;
    if !value.is_object() { return Err(invalid.into()); }
    let has_first_pull = value.get("portableFirstPull").is_some();
    let mut cfg: AppSettings = serde_json::from_value(value).map_err(|_| invalid)?;
    cfg.config_updated_at = cfg.config_updated_at.max(0);
    if !has_first_pull && cfg.config_updated_at > 0 { cfg.portable_first_pull = false; }
    if !matches!(cfg.permission_mode.as_str(), "ask" | "auto" | "full") { cfg.permission_mode = "ask".into(); }
    Ok(Some(cfg))
}

/// 防止失败后的默认配置覆盖原文件。
pub(crate) fn check_writable(dir: &Path, settings: &AppSettings) -> Result<(), String> {
    if let Some(error) = &settings.write_block { return Err(error.clone()); }
    read_settings(&dir.join("settings.json"))?;
    Ok(())
}
