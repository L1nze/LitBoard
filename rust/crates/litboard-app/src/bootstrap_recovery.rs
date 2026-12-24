//! 启动时的旧库导入与损坏主库恢复。

use super::*;
use litboard_assets::backup::{database_backups, install_database, recovery_snapshots, restore_snapshot_with};
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use rusqlite::ErrorCode;

const IMPORTED: &str = "migration:library.v1.json";

/// 先恢复损坏库，再备份并导入旧数据。
pub fn open_bootstrapped_library(cfg: &Path, lib: &Path, bootstrap: Option<&Path>) -> Result<WorkspaceService, String> {
    open_library(cfg, lib, bootstrap, true)
}

/// 桌面仅打开健康库，损坏时等待用户确认。
pub fn open_confirmed_library(cfg: &Path, lib: &Path, bootstrap: Option<&Path>) -> Result<WorkspaceService, String> {
    open_library(cfg, lib, bootstrap, false)
}

/// 统一校验、备份与旧数据导入流程。
fn open_library(cfg: &Path, lib: &Path, bootstrap: Option<&Path>, automatic: bool) -> Result<WorkspaceService, String> {
    for dir in [cfg, lib] {
        litboard_db::validate_research_directory(dir).map_err(|e| e.to_string())?;
    }
    for dir in [cfg,lib] { std::fs::create_dir_all(dir).map_err(|e|e.to_string())?; }
    if automatic {
        let backup = bootstrap.and_then(|dir| resolve_startup_data_paths(dir).legacy_backup_dir).or_else(|| {
            let settings = crate::app_settings::load_settings(cfg, lib);
            valid_abs_dir(Some(&settings.legacy_backup_dir))
        });
        recover_corrupt_library(cfg, lib, backup.as_deref())?;
    } else if library_damaged(lib)? {
        return Err("文献库已损坏，请重新启动并选择恢复来源".into());
    }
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
pub fn library_damaged(lib: &Path) -> Result<bool, String> {
    let path = lib.join("litboard.sqlite");
    if !litboard_db::research_file_exists(&path).map_err(|e| e.to_string())? {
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
    if !library_damaged(lib)? { return Ok(false); }
    let mut errors = Vec::new();
    for root in backup.into_iter().chain(std::iter::once(lib)) {
        match restore_directory(cfg, lib, root) {
            Ok(()) => return Ok(true),
            Err(e) => errors.push(e),
        }
    }
    Err(format!("LITBOARD_DB_CORRUPT：无可用备份，原库已保留。{}", errors.join("，")))
}

/// 用户只授权当前选择的文件或目录。
pub fn restore_selected(cfg: &Path, lib: &Path, source: &Path) -> Result<(), String> {
    if !library_damaged(lib)? { return Err("主库已恢复正常，拒绝替换".into()); }
    litboard_db::validate_research_directory(cfg).map_err(|e| e.to_string())?;
    if source.is_dir() { return restore_directory(cfg, lib, source); }
    if !litboard_db::research_file_exists(source).map_err(|e| e.to_string())? {
        return Err("找不到选定的备份文件".into());
    }
    restore_local(cfg, lib, source)
}

/// 跳过损坏条目，保持目录内的恢复边界。
fn restore_directory(cfg: &Path, lib: &Path, root: &Path) -> Result<(), String> {
    litboard_db::validate_research_directory(root).map_err(|e| e.to_string())?;
    let mut errors = Vec::new();
    match recovery_snapshots(root) {
        Ok(list) => for snap in list {
            match restore_snapshot_with(root, &snap.snapshot_id, lib, cfg, || invalidate(cfg)) {
                Ok(_) => return Ok(()),
                Err(e) => errors.push(e),
            }
        },
        Err(e) => errors.push(e),
    }
    for path in database_backups(root)? {
        match restore_local(cfg, lib, &path) {
            Ok(()) => return Ok(()),
            Err(e) => errors.push(e),
        }
    }
    Err(format!("目录中没有可用备份，原库已保留。{}", errors.join("，")))
}

/// 发布前废止旧基线的删除推断。
fn invalidate(cfg: &Path) -> Result<(), String> {
    litboard_sync::ledger_store::invalidate_sync_state(cfg).map_err(|e| e.to_string())
}

/// 通过暂存库检验旧副本，避免覆盖损坏原件。
fn restore_local(cfg: &Path, lib: &Path, path: &Path) -> Result<(), String> {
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
        if !library_damaged(lib)? { return Err("主库已恢复正常，拒绝替换".into()); }
        invalidate(cfg)?;
        install_database(&db, lib)?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(tmp);
    result
}
