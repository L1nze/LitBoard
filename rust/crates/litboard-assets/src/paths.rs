//! 受管配置子目录登记、路径重写与数据目录搬移（对齐 `electron/data-paths.js`）。

use litboard_model::WorkspaceSnapshot;
use std::fs;
use std::path::{Path, PathBuf};

/// 受管配置子目录清单（与 `electron/data-paths.js::MANAGED_CONFIG_DIRS` 一致）。
pub const MANAGED_CONFIG_DIRS: &[&str] = &[
    "annotation-images",
    "attachments",
    "restored-assets",
    "synced-attachments",
    "note-assets",
    "zotero-migrated-attachments",
    "open-access-pdf",
    "research",
];

/// 判断路径是否位于 `config_dir` 下的受管子目录内。
pub fn is_managed_config_path(value: &str, config_dir: &Path) -> bool {
    let p = Path::new(value);
    if !p.is_absolute() {
        return false;
    }
    let Ok(rel) = p.strip_prefix(config_dir) else { return false };
    rel.components()
        .next()
        .and_then(|c| c.as_os_str().to_str())
        .is_some_and(|first| MANAGED_CONFIG_DIRS.contains(&first))
}

/// 将受管路径从旧配置目录重写到新配置目录。
pub fn rebase_managed_path(value: &str, from_dir: &Path, to_dir: &Path) -> String {
    if !is_managed_config_path(value, from_dir) {
        return value.to_owned();
    }
    let Ok(rel) = Path::new(value).strip_prefix(from_dir) else { return value.to_owned() };
    to_dir.join(rel).to_string_lossy().into_owned()
}

/// 批量重写工作区中所有文献附件、截图与笔记资产的受管路径，返回变更条数。
pub fn rebase_workspace_paths(ws: &mut WorkspaceSnapshot, from_dir: &Path, to_dir: &Path) -> usize {
    let mut changed = 0;
    for paper in &mut ws.papers {
        for att in &mut paper.attachments {
            let next = rebase_managed_path(&att.path, from_dir, to_dir);
            if next != att.path { att.path = next; changed += 1; }
        }
        let next_pdf = rebase_managed_path(&paper.pdf_path, from_dir, to_dir);
        if next_pdf != paper.pdf_path { paper.pdf_path = next_pdf; changed += 1; }
        for ann in &mut paper.pdf_annotations {
            if let Some(img) = &mut ann.image_path {
                let next = rebase_managed_path(img, from_dir, to_dir);
                if next != *img { *img = next; changed += 1; }
            }
        }
    }
    for note in &mut ws.notes {
        if let Some(assets) = &mut note.assets {
            for asset in assets {
                let next = rebase_managed_path(&asset.path, from_dir, to_dir);
                if next != asset.path { asset.path = next; changed += 1; }
            }
        }
    }
    changed
}

/// 递归复制目录（供跨卷数据目录搬移使用）。
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<usize, String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    let mut copied = 0;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let target = dst.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copied += copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// 按搬移语义将受管子目录迁移到目标配置目录并清理源目录（先校验重叠避免半搬移）。
pub fn move_managed_dirs(from_dir: &Path, to_dir: &Path) -> Result<Vec<PathBuf>, String> {
    if from_dir == to_dir {
        return Ok(Vec::new());
    }
    if to_dir.starts_with(from_dir) {
        return Err(format!("cannot move managed dirs into subdirectory: {}", to_dir.display()));
    }
    fs::create_dir_all(to_dir).map_err(|e| e.to_string())?;
    let mut moved = Vec::new();
    for dir_name in MANAGED_CONFIG_DIRS {
        let src = from_dir.join(dir_name);
        if !src.exists() {
            continue;
        }
        let dst = to_dir.join(dir_name);
        if fs::rename(&src, &dst).is_err() {
            copy_dir_recursive(&src, &dst)?;
            fs::remove_dir_all(&src).map_err(|e| e.to_string())?;
        }
        moved.push(dst);
    }
    Ok(moved)
}
