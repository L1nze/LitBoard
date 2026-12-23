//! 启动时的旧库导入与损坏主库恢复。

use super::*;
use litboard_assets::{backup::install_database, list_snapshots, restore_snapshot};
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use rusqlite::ErrorCode;

const IMPORTED: &str = "migration:library.v1.json";

/// 先恢复损坏库，再备份并导入旧数据。
pub fn open_bootstrapped_library(cfg: &Path, lib: &Path, bootstrap: Option<&Path>) -> Result<WorkspaceService, String> {
    let backup = bootstrap.and_then(|dir| resolve_startup_data_paths(dir).legacy_backup_dir).or_else(|| {
        let settings = crate::app_settings::load_settings(cfg, lib);
        valid_abs_dir(Some(&settings.legacy_backup_dir))
    });
    recover_corrupt_library(cfg, lib, backup.as_deref())?;
    ensure_pre_rust_backup(lib)?;
    let mut svc = WorkspaceService::open(cfg, lib).map_err(|e| e.to_string())?;
    for dir in [Some(lib), Some(cfg), bootstrap].into_iter().flatten() {
        if import_legacy_library(&mut svc, dir)? { break; }
    }
    Ok(svc)
}

/// 仅向空库导入旧版工作区，保留原文件。
pub fn import_legacy_library(svc: &mut WorkspaceService, dir: &Path) -> Result<bool, String> {
    let ws = svc.workspace();
    if !ws.papers.is_empty() || !ws.notes.is_empty() || !ws.folders.is_empty() || !ws.saved_searches.is_empty()
        || !ws.tag_color_records.is_empty() || svc.get_read_position(IMPORTED).map_err(|e| e.to_string())?.is_some()
    { return Ok(false); }
    let mut errors = Vec::new();
    for name in ["library.v1.json", "library.v1.json.tmp", "library.v1.json.bak"] {
        let path = dir.join(name);
        if !path.try_exists().map_err(|e| e.to_string())? { continue; }
        match parse_legacy(&path) {
            Ok(ws) => {
                svc.replace_all(ws).map_err(|e| e.to_string())?;
                svc.set_read_position(IMPORTED, &Value::Bool(true)).map_err(|e| e.to_string())?;
                return Ok(true);
            }
            Err(e) => errors.push(format!("{}：{e}", path.display())),
        }
    }
    if errors.is_empty() { Ok(false) } else { Err(format!("旧库导入失败：{}", errors.join("，"))) }
}

/// 同时接受旧版文献数组和工作区对象。
fn parse_legacy(path: &Path) -> Result<WorkspaceSnapshot, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let mut raw: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if raw.is_array() { raw = serde_json::json!({"papers":raw}); }
    if !raw.get("papers").is_some_and(Value::is_array) { return Err("缺少文献列表".into()); }
    serde_json::from_value(raw).map_err(|e| e.to_string())
}

/// 仅确认真实损坏，权限或锁错误不触发替换。
fn damaged(lib: &Path) -> Result<bool, String> {
    let path = lib.join("litboard.sqlite");
    if !path.try_exists().map_err(|e| e.to_string())? {
        return lib.join("litboard.sqlite-wal").try_exists().map_err(|e| e.to_string());
    }
    if fs::metadata(&path).map_err(|e| e.to_string())?.len() == 0 { return Ok(true); }
    let result = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|db| db.query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0)));
    match result {
        Ok(s) => Ok(s != "ok"),
        Err(e) if matches!(e.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)) => Ok(true),
        Err(e) => Err(format!("无法检查主库：{e}")),
    }
}

/// 优先尝试快照，随后验证本地历史副本。
pub fn recover_corrupt_library(cfg: &Path, lib: &Path, backup: Option<&Path>) -> Result<bool, String> {
    if !damaged(lib)? { return Ok(false); }
    let mut errors = Vec::new();
    if let Some(root) = backup {
        match list_snapshots(root) {
            Ok(list) => for snap in list {
                match restore_snapshot(root, &snap.snapshot_id, lib, cfg) {
                    Ok(_) => return Ok(true),
                    Err(e) => errors.push(e),
                }
            },
            Err(e) => errors.push(e),
        }
    }
    for name in ["litboard.sqlite.bak", "litboard.sqlite.pre-rust.bak"] {
        let path = lib.join(name);
        if !path.is_file() { continue; }
        match restore_local(lib, &path) {
            Ok(()) => return Ok(true),
            Err(e) => errors.push(e),
        }
    }
    Err(format!("LITBOARD_DB_CORRUPT：无可用备份，原库已保留。{}", errors.join("，")))
}

/// 通过暂存库检验旧副本，避免覆盖损坏原件。
fn restore_local(lib: &Path, path: &Path) -> Result<(), String> {
    let token = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?;
    let tmp = lib.join(format!(".recover-{}", token.as_nanos()));
    fs::create_dir(&tmp).map_err(|e| e.to_string())?;
    let result = (|| {
        let db = tmp.join("litboard.sqlite");
        vacuum_readonly_into(path, &db)?;
        let probe = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
        probe.prepare("SELECT id, data FROM papers").map_err(|e| e.to_string())?;
        drop(probe);
        drop(WorkspaceService::open(&tmp, &tmp).map_err(|e| e.to_string())?);
        install_database(&db, lib)?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(tmp);
    result
}
