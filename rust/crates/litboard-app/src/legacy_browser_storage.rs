//! 读取旧 LitBoard 浏览器存储，并按文献库完成一次回收站标记迁移。

mod framing;
mod origin;
mod prefs;
mod snapshot;
mod table;

pub use prefs::{LegacyTableColumn, LegacyUiPreferences};

use crate::state::AppState;
use litboard_library::WorkspaceService;
use litboard_types::PaperId;
use origin::{Deletion, LegacyOrigin, exists, matching_ids};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::path::Path;

const HIDDEN_KEY: &str = "litboard.hiddenPurged.v1";
const RECEIPT: &str = "migration:electron-local-trash-v1";
const LOCK: &str = ".legacy-trash-v1.lock";
const COMPLETE: &str = ".legacy-trash-v1.complete";
const MAX_EXPORT: u64 = 512 * 1024;
const MAX_IDS: usize = 16_384;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedExport {
    version: u8,
    source: String,
    library_dir: std::path::PathBuf,
    hidden_purged: Value,
}

/// 仅在尚无 Rust 设置时读取白名单偏好。
pub fn read_ui_preferences(config_dir: &Path, library_dir: &Path, bootstrap_dir: Option<&Path>) -> Result<Option<LegacyUiPreferences>, String> {
    let settings = config_dir.join("settings.json");
    if exists(&settings)? || !exists(&config_dir.join("Local Storage"))? { return Ok(None); }
    let Some(origin) = LegacyOrigin::confirm(config_dir, library_dir, bootstrap_dir, false)? else { return Ok(None); };
    let mut db = browser(&origin)?;
    let preferences = prefs::preferences(&mut db)?;
    Ok((!exists(&settings)?).then_some(preferences))
}

impl AppState {
    /// 自动读取已确认的旧版回收站标记。
    pub(crate) fn migrate_legacy_browser_trash(&mut self) -> Result<usize, String> {
        if self.housekeeping.bootstrap_dir.is_none() { return Ok(0); }
        self.migrate_browser_trash(None)
    }

    /// 导入用户明确选取的旧版隐藏标记文件。
    pub fn import_legacy_trash_export(&mut self, path: &Path) -> Result<usize, String> {
        if self.library.is_none() { return Err("请选择正式文献库后再导入旧版标记".into()); }
        self.migrate_browser_trash(Some(path))
    }

    /// 冻结删除版本后依次提交标记及迁移回执。
    fn migrate_browser_trash(&mut self, selected: Option<&Path>) -> Result<usize, String> {
        let Some(service) = self.library.as_ref() else { return Ok(0); };
        let Some(config) = self.config_dir.as_deref() else { return Ok(0); };
        let Some(library) = self.library_dir.as_deref() else { return Ok(0); };
        if completed(service, library)? { return Ok(0); }
        let origin = LegacyOrigin::confirm(config, library, self.housekeeping.bootstrap_dir.as_deref(), selected.is_some())?;
        let Some(origin) = origin else {
            if selected.is_some() || exists(&config.join("Local Storage"))? {
                return Err("缺少能核对当前库的首次升级备份".into());
            }
            return Ok(0);
        };
        let _lock = library_lock(&origin.library)?;
        if completed(service, &origin.library)? { return Ok(0); }
        let items = migration_items(service, &origin, selected)?;
        self.apply_migration_items(&origin.library, items)
    }

    /// 写入标记后保存持久的同库回执。
    fn apply_migration_items(&mut self, library: &Path, items: Vec<Deletion>) -> Result<usize, String> {
        let ids = matching_ids(items, self.workspace_ref());
        let count = self.import_legacy_trash_marks(&ids)?;
        let service = self.library.as_ref().ok_or("当前文献库未打开")?;
        service.set_read_position(RECEIPT, &Value::Bool(true)).map_err(message)?;
        let path = library.join(COMPLETE);
        if !exists(&path)? { OpenOptions::new().write(true).create_new(true).open(path).map_err(message)?; }
        Ok(count)
    }
}

/// 重试使用已冻结的删除版本和原始候选。
fn migration_items(service: &WorkspaceService, origin: &LegacyOrigin, selected: Option<&Path>) -> Result<Vec<Deletion>, String> {
    if let Some(receipt) = service.get_read_position(RECEIPT).map_err(message)? {
        let saved: Vec<Deletion> = serde_json::from_value(receipt).map_err(message)?;
        if saved.len() > MAX_IDS { return Err("旧标记迁移回执超过上限".into()); }
        return Ok(saved);
    }
    let ids = match selected {
        Some(path) => file_ids(path, &origin.library)?,
        None => browser_ids(&mut browser(origin)?)?,
    };
    let items = origin.deletions(service.workspace(), |id| ids.contains(id))?;
    service.set_read_position(RECEIPT, &serde_json::to_value(&items).map_err(message)?).map_err(message)?;
    Ok(items)
}

/// 回执随库携带，目录回执跨库备份恢复。
fn completed(service: &WorkspaceService, library: &Path) -> Result<bool, String> {
    let path = library.join(COMPLETE);
    if exists(&path)? {
        if !snapshot::checked_metadata(&path)?.is_file() { return Err("旧标记迁移回执路径无效".into()); }
        return Ok(true);
    }
    Ok(service.get_read_position(RECEIPT).map_err(message)? == Some(Value::Bool(true)))
}

/// 协调同一文献库的并发首启和导入。
fn library_lock(library: &Path) -> Result<File, String> {
    let path = library.join(LOCK);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // OPEN_REPARSE_POINT
    }
    if exists(&path)? && !snapshot::checked_metadata(&path)?.is_file() { return Err("旧标记迁移锁路径无效".into()); }
    let file = options.open(path).map_err(message)?;
    file.try_lock().map_err(|_| "另一进程正在迁移此文献库，请重新打开后重试")?;
    Ok(file)
}

/// 只读取已核实版本的 Chromium 存储。
fn browser(origin: &LegacyOrigin) -> Result<rusty_leveldb::DB, String> {
    let files = snapshot::capture(&origin.config)?;
    let mut db = snapshot::open(&files)?;
    prefs::validate_version(&mut db)?;
    Ok(db)
}

/// 读取固定旧键的最后一个有效版本。
fn browser_ids(db: &mut rusty_leveldb::DB) -> Result<BTreeSet<PaperId>, String> {
    let Some(raw) = prefs::text(db, HIDDEN_KEY)? else { return Ok(BTreeSet::new()); };
    hidden_ids(serde_json::from_str(&raw).map_err(|_| "旧版永久隐藏标记格式无效")?)
}

/// 校验用户选择的受限旧版导出内容。
fn file_ids(path: &Path, library: &Path) -> Result<BTreeSet<PaperId>, String> {
    let (_, bytes) = snapshot::read_member(path, MAX_EXPORT)?;
    let selected: SelectedExport = serde_json::from_slice(&bytes).map_err(|_| "旧版标记导出格式无效")?;
    if selected.version != 1 || selected.source != "litboard/electron-v1.1.0/file://" || !selected.library_dir.is_absolute()
        || selected.library_dir.canonicalize().map_err(message)? != library {
        return Err("旧版标记导出不属于当前文献库".into());
    }
    hidden_ids(selected.hidden_purged)
}

/// 对象取键名，数组取字符串 ID。
fn hidden_ids(raw: Value) -> Result<BTreeSet<PaperId>, String> {
    let ids = match raw {
        Value::Object(entries) => entries.into_iter().map(|(id, _)| id).collect::<Vec<_>>(),
        Value::Array(items) => items.into_iter().map(|id| id.as_str().map(str::to_owned).ok_or("旧标记 ID 无效"))
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err("旧版永久隐藏标记格式无效".into()),
    };
    if ids.len() > MAX_IDS { return Err("旧版永久隐藏标记超过迁移上限".into()); }
    ids.into_iter().map(|id| {
        if id.len() > 512 || id.chars().any(char::is_control) { return Err("旧标记 ID 无效".into()); }
        PaperId::new(id).map_err(message)
    }).collect()
}

/// 保留错误内容以提示恢复入口。
fn message(error: impl std::fmt::Display) -> String { error.to_string() }

#[cfg(test)]
mod tests;
