//! 旧版受管路径重定位只接受源和目标逐项一致的副本。

use super::*;
use litboard_assets::{rebase_managed_path, rebase_workspace_paths, sha256_file};
use litboard_db::{LibraryDb, research_file_exists, validate_research_directory};
use litboard_model::WorkspaceSnapshot;

/// 核实迁移方向和资产后，按工作区签名提交路径。
pub(super) fn resume(paths: &StartupDataPaths, task: &Value) -> Result<(), String> {
    let dir = |key| valid_abs_dir(task.get(key).and_then(Value::as_str)).ok_or("旧版重定位路径无效");
    let from = dir("fromConfigDir")?;
    let to = dir("toConfigDir")?;
    let current = validate_research_directory(&paths.config_dir).map_err(|e| e.to_string())?;
    if current.is_none() || validate_research_directory(&to).map_err(|e| e.to_string())? != current {
        return Err("重定位目标与当前配置不符".into());
    }
    let mut db = LibraryDb::open(&paths.library_dir).map_err(|e| e.to_string())?;
    let (mut ws, base) = db.load_state_with_signatures().map_err(|e| e.to_string())?;
    verify_paths(&ws, &from, &to)?;
    if rebase_workspace_paths(&mut ws, &from, &to) > 0 {
        db.save_rebased(&ws, &base).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 核查即将改写的附件、截图与笔记文件。
fn verify_paths(ws: &WorkspaceSnapshot, from: &Path, to: &Path) -> Result<(), String> {
    for paper in &ws.papers {
        verify_file(&paper.pdf_path, from, to)?;
        for attachment in &paper.attachments { verify_file(&attachment.path, from, to)?; }
        for image in paper.pdf_annotations.iter().filter_map(|a| a.image_path.as_deref()) {
            verify_file(image, from, to)?;
        }
    }
    for asset in ws.notes.iter().flat_map(|n| n.assets.iter().flatten()) {
        verify_file(&asset.path, from, to)?;
    }
    Ok(())
}

/// 拒绝缺失、跳转及内容冲突的副本。
fn verify_file(value: &str, from: &Path, to: &Path) -> Result<(), String> {
    let target = rebase_managed_path(value, from, to);
    if target == value { return Ok(()); }
    let src = Path::new(value);
    let dst = Path::new(&target);
    for path in [src, dst] {
        if !research_file_exists(path).map_err(|e| e.to_string())? {
            return Err(format!("受管文件缺失：{}", path.display()));
        }
    }
    if sha256_file(src)? != sha256_file(dst)? { return Err("受管文件副本不一致".into()); }
    Ok(())
}
