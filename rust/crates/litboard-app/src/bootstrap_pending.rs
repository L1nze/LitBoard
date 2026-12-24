//! 旧版定位任务只在有可靠路径证据时续办。

use super::*;
#[path = "bootstrap_rebase.rs"]
mod rebase;

/// 检查中断任务，拒绝把缺失的源库当作新库。
pub(super) fn check(paths: &StartupDataPaths, object: &Map<String, Value>) -> Result<(), String> {
    if object.get("fatalError").and_then(Value::as_bool) == Some(true)
        || object.get("fatalReadError").and_then(Value::as_bool) == Some(true) {
        return Err("旧版定位文件报告路径错误，请先核实原库与定位文件".into());
    }
    if active(object, "pending") || active(object, "pendingRebase") {
        let db = paths.library_dir.join("litboard.sqlite");
        if !db.is_file() && !paths.library_dir.join("litboard.sqlite-wal").is_file() {
            return Err(format!("旧版搬移未完成，找不到原库 {}。请保留两处数据和 .bak，手动核对并合并后再启动。", db.display()));
        }
    }
    Ok(())
}

/// 仅非空任务标记参与恢复。
fn active(object: &Map<String, Value>, key: &str) -> bool {
    object.get(key).is_some_and(|value| !value.is_null() && value != false)
}

/// 路径已一致的旧任务可安全结束，无需复制或清理。
fn already_current(value: &Value, paths: &StartupDataPaths) -> bool {
    [("configDir", &paths.config_dir), ("libraryDir", &paths.library_dir)].iter().all(|(key, current)| {
        let Some(requested) = valid_abs_dir(value.get(key).and_then(Value::as_str)) else { return false };
        requested.canonicalize().is_ok_and(|dir| current.canonicalize().is_ok_and(|actual| actual == dir))
    })
}

/// 重定位任务需要在打开工作区前释放已有连接。
pub fn needs_rebase(paths: &StartupDataPaths) -> Result<bool, String> {
    if paths.bootstrap_dir.as_os_str().is_empty() { return Ok(false); }
    let raw = read_locator_object(&paths.bootstrap_dir.join(LOCATOR_FILE))?;
    Ok(active(&raw, "pendingRebase"))
}

/// 保留未核实任务、原件和旧备份，提示手动合并。
pub fn finish_locator_tasks(paths: &StartupDataPaths) -> Result<Option<String>, String> {
    let root = &paths.bootstrap_dir;
    if root.as_os_str().is_empty() { return Ok(None); }
    let file = root.join(LOCATOR_FILE);
    let mut raw = read_locator_object(&file)?;
    let mut changed = false;
    if raw.get("pending").is_some_and(|pending| already_current(pending, paths)) {
        raw.remove("pending");
        changed = true;
    }
    if !active(&raw, "pending") && let Some(task) = raw.get("pendingRebase").filter(|v| v.is_object()) {
        rebase::resume(paths, task).map_err(|e| format!("旧版路径重定位未完成。{e}。请保留原目录和 .bak，手动核对并合并。"))?;
        raw.remove("pendingRebase");
        changed = true;
    }
    if changed {
        atomic_write_bytes(&file, &serde_json::to_vec_pretty(&raw).map_err(|e| e.to_string())?)?;
    }
    if ["pending", "pendingRebase", "pendingCleanup", "runtimeSweep"].iter().any(|key| active(&raw, key)) {
        return Ok(Some(format!("旧版搬移或清理尚未完成。已保留原目录及 .bak。请核对 {} 中的路径，确认两处内容后手动合并。", file.display())));
    }
    Ok(None)
}
