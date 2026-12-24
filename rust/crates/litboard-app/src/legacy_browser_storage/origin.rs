//! 仅凭启动定位与首启快照确认旧 Chromium 配置所属文献库。

use super::snapshot::{checked_metadata, read_member};
use crate::data_bootstrap::LOCATOR_FILE;
use litboard_model::WorkspaceSnapshot;
use litboard_types::PaperId;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::fmt::Write;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const MAX_LOCATOR: u64 = 128 * 1024;
const BACKUP_NAME: &str = "litboard.sqlite.pre-rust.bak";

pub(super) struct LegacyOrigin {
    pub(super) config: PathBuf,
    pub(super) library: PathBuf,
    backup: Connection,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Deletion {
    pub(super) id: PaperId,
    pub(super) deleted_at: i64,
    pub(super) added_at: i64,
}

impl LegacyOrigin {
    /// 核验首启快照和当前生效旧路径。
    pub(super) fn confirm(config: &Path, library: &Path, bootstrap: Option<&Path>, explicit: bool) -> Result<Option<Self>, String> {
        if bootstrap.is_none() && !explicit { return Ok(None); }
        let backup = library.join(BACKUP_NAME);
        if !exists(&backup)? { return Ok(None); }
        let config = directory(config)?;
        let library = directory(library)?;
        let Some(backup) = open_backup(&library)? else { return Ok(None); };
        if let Some(root) = bootstrap { verify_locator(root, &config, &library)?; }
        else if config != library { return Err("分离目录缺少可确认的旧版路径定位".into()); }
        if config != library && exists(&config.join("litboard.sqlite"))? {
            return Err("配置目录可指向多个文献库，无法确定旧标记归属".into());
        }
        Ok(Some(Self { config, library, backup }))
    }

    /// 只保留仍匹配旧库删除事件的标记。
    pub(super) fn deletions(&self, workspace: &WorkspaceSnapshot, ids: impl Fn(&PaperId) -> bool) -> Result<Vec<Deletion>, String> {
        let mut query = self.backup.prepare("SELECT deleted_at, added_at FROM papers WHERE id = ?1").map_err(message)?;
        let mut result = Vec::new();
        for paper in &workspace.papers {
            let Some(deleted_at) = paper.deleted_at.filter(|at| *at > 0 && ids(&paper.id)) else { continue; };
            let exact = query.query_row([paper.id.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional().map_err(message)?;
            if exact == Some((Some(deleted_at), paper.added_at)) {
                result.push(Deletion { id: paper.id.clone(), deleted_at, added_at: paper.added_at });
            }
        }
        Ok(result)
    }
}

/// 同库恢复重试只处理已冻结的删除版本。
pub(super) fn matching_ids(items: Vec<Deletion>, ws: &WorkspaceSnapshot) -> Vec<PaperId> {
    let current: std::collections::BTreeMap<_, _> = ws.papers.iter()
        .map(|p| (&p.id, (p.deleted_at, p.added_at))).collect();
    items.into_iter().filter(|d| current.get(&d.id) == Some(&(Some(d.deleted_at), d.added_at)))
        .map(|item| item.id).collect()
}

/// 仅接受直接绑定当前库的正式定位。
fn verify_locator(root: &Path, config: &Path, library: &Path) -> Result<(), String> {
    let root = directory(root)?;
    let file = root.join(LOCATOR_FILE);
    if !exists(&file)? { return require_colocated(&root, config, library); }
    let (_, bytes) = read_member(&file, MAX_LOCATOR)?;
    let locator: Value = serde_json::from_slice(&bytes).map_err(message)?;
    verify_locator_version(&locator)?;
    let to_directory = |key| locator.get(key).and_then(Value::as_str).map(Path::new).filter(|path| path.is_absolute());
    match (to_directory("configDir"), to_directory("libraryDir")) {
        (Some(cfg), Some(lib)) if directory(cfg)? == config && directory(lib)? == library => Ok(()),
        (None, None) if locator.get("configDir").is_none() && locator.get("libraryDir").is_none() => {
            require_colocated(&root, config, library)
        }
        _ => Err("旧版配置与当前文献库的定位不一致".into()),
    }
}

/// 默认位置只允许同一个根目录。
fn require_colocated(root: &Path, config: &Path, library: &Path) -> Result<(), String> {
    if config == library && config == root { Ok(()) }
    else { Err("旧版定位缺少配置与库的完整绑定".into()) }
}

/// 拒绝未完成搬移及未知定位版本。
fn verify_locator_version(locator: &Value) -> Result<(), String> {
    let Some(object) = locator.as_object() else { return Err("旧版定位文件格式无效".into()); };
    if ["fatalError", "pending", "pendingRebase", "fatalReadError"].iter().any(|key| object.contains_key(*key)) {
        return Err("旧版目录迁移尚未完成".into());
    }
    if object.is_empty() || object.get("version").and_then(Value::as_u64) == Some(1) { return Ok(()); }
    Err("旧版定位文件版本无法确认".into())
}

/// 核对只读快照的旧版数据库指纹。
fn open_backup(library: &Path) -> Result<Option<Connection>, String> {
    let path = library.join(BACKUP_NAME);
    if !checked_metadata(&path)?.is_file() { return Err("首次升级备份路径无效".into()); }
    for suffix in ["-wal", "-shm", "-journal"] {
        if exists(&library.join(format!("{BACKUP_NAME}{suffix}")))? {
            return Err("首次升级备份正在使用或快照不完整".into());
        }
    }
    let uri = immutable_uri(&path)?;
    let db = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI).map_err(message)?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0)).map_err(message)?;
    if version != 8 { return Ok(None); }
    let language: Option<String> = db.query_row("SELECT value FROM settings WHERE key = 'uiLang'", [], |r| r.get(0))
        .optional().map_err(message)?;
    if !matches!(language.as_deref(), Some("\"en\"" | "\"zh-CN\"")) { return Ok(None); }
    Ok(Some(db))
}

/// 生成只读 SQLite URI，避免写入预写文件。
fn immutable_uri(path: &Path) -> Result<String, String> {
    let text = path.to_str().ok_or("首次升级备份的路径编码不受支持")?;
    #[cfg(windows)]
    let text = {
        let path = text.strip_prefix(r"\\?\").unwrap_or(text);
        if !path.as_bytes().get(1..3).is_some_and(|part| part == b":\\") {
            return Err("首次升级备份必须在本地磁盘上".into());
        }
        path.replace('\\', "/")
    };
    let mut uri = String::from("file:");
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'_' | b'-' | b'.') {
            uri.push(char::from(byte));
        } else {
            write!(uri, "%{byte:02X}").map_err(message)?;
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    Ok(uri)
}

/// 规范化已检查的目录路径。
fn directory(path: &Path) -> Result<PathBuf, String> {
    if !checked_metadata(path)?.is_dir() { return Err("旧库所在目录无效".into()); }
    path.canonicalize().map_err(message)
}

/// 显式区分不存在、占用和权限错误。
pub(super) fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(message(error)),
    }
}

/// 将只读核验错误转成提示文本。
fn message(error: impl std::fmt::Display) -> String { error.to_string() }
