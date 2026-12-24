//! 浏览器配对配置和凭据分开保存，兼容 Electron 数据库和旧 Rust 文件。

use super::generate_high_entropy_token;
use crate::cred_vault::{ProtectedFileCredentialStore, atomic_write_bytes};
use litboard_bridge::DEFAULT_BRIDGE_PORT;
use litboard_platform::CredentialStore;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

const CONFIG: &str = "bridge_config.json";
const CREDENTIAL_DIR: &str = ".bridge-credentials";
const TOKEN_SLOT: &str = "extension:token";

#[derive(Deserialize, Serialize)]
struct Config {
    enabled: bool,
    port: u16,
    #[serde(default, skip_serializing)]
    token: String,
}

/// 读取已保存的配对，有需要时先保护旧令牌再迁移开关。
pub(super) fn load(config: Option<&Path>, library: Option<&Path>) -> Result<(bool, u16, String), String> {
    let Some(config) = config else { return Ok(fresh()); };
    let vault = ProtectedFileCredentialStore::open(&config.join(CREDENTIAL_DIR));
    let saved = vault.get(TOKEN_SLOT).map_err(|_| "无法读取扩展配对凭据")?;
    if let Some(previous) = read_config(config)? {
        let rewrite = !previous.token.is_empty();
        let token = saved.or_else(|| valid_token(&previous.token).then_some(previous.token))
            .filter(|token| valid_token(token)).ok_or("扩展配对令牌缺失或无效")?;
        if rewrite { save(config, previous.enabled, previous.port, &token)?; }
        return Ok((previous.enabled, previous.port, token));
    }
    if let Some((enabled, token)) = library.map(read_legacy).transpose()?.flatten() {
        let token = saved.or(token).unwrap_or_else(generate_high_entropy_token);
        save(config, enabled, DEFAULT_BRIDGE_PORT, &token)?;
        return Ok((enabled, DEFAULT_BRIDGE_PORT, token));
    }
    Ok((false, DEFAULT_BRIDGE_PORT, saved.unwrap_or_else(generate_high_entropy_token)))
}

/// 更新保护凭据后，原子提交开关和端口。
pub(super) fn save(config: &Path, enabled: bool, port: u16, token: &str) -> Result<(), String> {
    if !valid_token(token) { return Err("扩展配对令牌无效，请重置令牌".into()); }
    let vault = ProtectedFileCredentialStore::open(&config.join(CREDENTIAL_DIR));
    let cached = vault.get(TOKEN_SLOT).map_err(|_| "无法读取扩展配对凭据")?;
    let changed = cached.as_deref() != Some(token);
    let cfg = Config { enabled, port, token: String::new() };
    let bytes = serde_json::to_vec_pretty(&cfg).map_err(|_| "无法编码扩展设置")?;
    if changed { vault.set(TOKEN_SLOT, token).map_err(|_| "无法保存扩展配对凭据")?; }
    if let Err(error) = atomic_write_bytes(&config.join(CONFIG), &bytes) {
        if changed {
            let rollback = match cached {
                Some(old) => vault.set(TOKEN_SLOT, &old),
                None => vault.delete(TOKEN_SLOT),
            };
            rollback.map_err(|_| "保存扩展设置失败，无法恢复旧配对凭据")?;
        }
        return Err(format!("无法保存扩展设置：{error}"));
    }
    Ok(())
}

/// 没有启用记录的新库使用关闭状态。
fn fresh() -> (bool, u16, String) {
    (false, DEFAULT_BRIDGE_PORT, generate_high_entropy_token())
}

/// 配置损坏时保留旧文件并停止接收。
fn read_config(config: &Path) -> Result<Option<Config>, String> {
    match fs::read(config.join(CONFIG)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| "扩展设置损坏".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err("无法读取扩展设置".into()),
    }
}

/// 只读旧库的开关和令牌，识别明确关闭与旧版默认开启。
fn read_legacy(library: &Path) -> Result<Option<(bool, Option<String>)>, String> {
    let path = library.join("litboard.sqlite");
    if !path.try_exists().map_err(|_| "无法检查旧扩展设置")? { return Ok(None); }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "无法读取旧扩展设置")?;
    let enabled = old_setting(&db, "bridgeEnabled")?.and_then(|v| v.as_bool());
    let token = old_setting(&db, "bridgeToken")?.and_then(|v| {
        v.as_str().filter(|s| valid_token(s)).map(str::to_owned)
    });
    Ok((enabled.is_some() || token.is_some()).then(|| (enabled.unwrap_or(true), token)))
}

/// 读取 Electron 用 JSON 保存的单项设置。
fn old_setting(db: &Connection, key: &str) -> Result<Option<serde_json::Value>, String> {
    let raw: Option<String> = db.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
        .optional().map_err(|_| "无法读取旧扩展设置")?;
    Ok(raw.and_then(|text| serde_json::from_str(&text).ok()))
}

/// 仅接受历史版本生成的二十四字节十六进制令牌。
fn valid_token(token: &str) -> bool {
    token.len() == 48 && token.bytes().all(|b| b.is_ascii_hexdigit())
}
