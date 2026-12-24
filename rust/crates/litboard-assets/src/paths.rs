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

/// 仅随文献库搬移的桌面受管附件目录。
pub const LIBRARY_ATTACHMENT_DIRS: &[&str] = &["bridge_pdfs", "pdfs"];

/// 判断路径是否位于 `config_dir` 下的受管子目录内。
pub fn is_managed_config_path(value: &str, config_dir: &Path) -> bool {
    managed_relative_path(value, config_dir, MANAGED_CONFIG_DIRS).is_some()
}

/// 获取受管文件相对于旧根目录的路径，兼容 Windows 规范路径。
fn managed_relative_path<'a>(value: &'a str, root: &Path, dirs: &[&str]) -> Option<&'a Path> {
    let path = Path::new(value);
    if !path.is_absolute() { return None; }
    let relative = relative_path(path, root)?;
    let first = relative.components().next()?.as_os_str();
    dirs.iter().any(|dir| {
        if cfg!(windows) { first.eq_ignore_ascii_case(dir) } else { first == *dir }
    }).then_some(relative)
}

/// 先比较原路径，Windows 路径还可能采用不同的大小写或设备前缀。
fn relative_path<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    if let Ok(relative) = path.strip_prefix(root) { return Some(relative); }
    #[cfg(windows)]
    {
        windows_relative_path(path, root)
            .or_else(|| windows_relative_path(path, &root.canonicalize().ok()?))
    }
    #[cfg(not(windows))]
    None
}

/// 按组件比较 Windows 路径，保留原附件的相对尾段。
#[cfg(windows)]
fn windows_relative_path<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    if !root.is_absolute() { return None; }
    let mut parts = path.components();
    for component in root.components() {
        if !windows_component_eq(parts.next()?, component) { return None; }
    }
    Some(parts.as_path())
}

/// 等同 Windows 普通和 verbatim 盘符、UNC 前缀与大小写差异。
#[cfg(windows)]
fn windows_component_eq(a: std::path::Component<'_>, b: std::path::Component<'_>) -> bool {
    use std::path::{Component, Prefix};
    match (a, b) {
        (Component::Prefix(a), Component::Prefix(b)) => match (a.kind(), b.kind()) {
            (Prefix::Disk(a) | Prefix::VerbatimDisk(a), Prefix::Disk(b) | Prefix::VerbatimDisk(b)) => a == b,
            (Prefix::UNC(a, x) | Prefix::VerbatimUNC(a, x), Prefix::UNC(b, y) | Prefix::VerbatimUNC(b, y)) => {
                a.eq_ignore_ascii_case(b) && x.eq_ignore_ascii_case(y)
            }
            _ => a == b,
        },
        (Component::Normal(a), Component::Normal(b)) => a.eq_ignore_ascii_case(b),
        _ => a == b,
    }
}

/// 将受管路径从旧配置目录重写到新配置目录。
pub fn rebase_managed_path(value: &str, from_dir: &Path, to_dir: &Path) -> String {
    rebase_path(value, from_dir, to_dir, MANAGED_CONFIG_DIRS)
}

/// 仅重写指定的受管目录内的路径。
fn rebase_path(value: &str, from_dir: &Path, to_dir: &Path, dirs: &[&str]) -> String {
    managed_relative_path(value, from_dir, dirs).map_or_else(
        || value.to_owned(),
        |relative| to_dir.join(relative).to_string_lossy().into_owned(),
    )
}

/// 批量重写工作区中所有文献附件、截图与笔记资产的受管路径，返回变更条数。
pub fn rebase_workspace_paths(ws: &mut WorkspaceSnapshot, from_dir: &Path, to_dir: &Path) -> usize {
    rebase_paths(ws, |value| rebase_managed_path(value, from_dir, to_dir))
}

/// 仅重写文献库专有的附件路径。
pub fn rebase_library_attachment_paths(ws: &mut WorkspaceSnapshot, from_dir: &Path, to_dir: &Path) -> usize {
    rebase_paths(ws, |value| rebase_path(value, from_dir, to_dir, LIBRARY_ATTACHMENT_DIRS))
}

/// 对工作区的文献附件、截图和笔记资产统一应用路径转换。
fn rebase_paths(ws: &mut WorkspaceSnapshot, rebase: impl Fn(&str) -> String) -> usize {
    let mut changed = 0;
    for paper in &mut ws.papers {
        for att in &mut paper.attachments {
            let next = rebase(&att.path);
            if next != att.path { att.path = next; changed += 1; }
        }
        let next_pdf = rebase(&paper.pdf_path);
        if next_pdf != paper.pdf_path { paper.pdf_path = next_pdf; changed += 1; }
        for ann in &mut paper.pdf_annotations {
            if let Some(img) = &mut ann.image_path {
                let next = rebase(img);
                if next != *img { *img = next; changed += 1; }
            }
        }
    }
    for note in &mut ws.notes {
        if let Some(assets) = &mut note.assets {
            for asset in assets {
                let next = rebase(&asset.path);
                if next != asset.path { asset.path = next; changed += 1; }
            }
        }
    }
    changed
}

/// 已停用的索引及日志留在旧目录。
pub fn retired_research_file(name: &std::ffi::OsStr) -> bool {
    ["vec.db", "vec.db-wal", "vec.db-shm", "vec.db-journal"]
        .iter().any(|old| name.eq_ignore_ascii_case(old))
}

/// 已迁移的旧库、归属记录及日志均留在原处。
pub fn legacy_research_file(name: &std::ffi::OsStr) -> bool {
    ["research.db", "research.db-wal", "research.db-shm", "research.db-journal", "research.db.litboard-owner.json", "research.db.litboard-migration.json"]
        .iter().any(|old| name.eq_ignore_ascii_case(old))
        || name.to_str().is_some_and(|name| name.starts_with("research.db.litboard-state-") || name.starts_with(".research-record-"))
}

/// 已停用的索引、旧库与外部项目缓存不可作为搬移内容。
pub fn skip_moved_entry(name: &std::ffi::OsStr, research: bool) -> bool {
    name.eq_ignore_ascii_case(".ai_cache") || name.eq_ignore_ascii_case(".ai-cache")
        || research && (retired_research_file(name) || legacy_research_file(name))
}

/// 存在跳过的内容时保留完整来源，防止旧入口清理未复制的数据。
pub fn keep_source(dir: &Path) -> bool {
    let research = dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("research"));
    has_preserved_contents(dir, research)
}

/// 检查受管目录内是否有必须保留的原件。
fn has_preserved_contents(dir: &Path, research: bool) -> bool {
    if litboard_db::validate_research_directory(dir).ok().flatten().is_none() { return true; }
    fs::read_dir(dir).map_or(true, |mut entries| entries.any(|entry| {
        let Ok(entry) = entry else { return true; };
        if skip_moved_entry(&entry.file_name(), research) { return true; }
        entry.file_type().map_or(true, |kind| !kind.is_file() && (!kind.is_dir() || has_preserved_contents(&entry.path(), research)))
    }))
}

/// 递归复制目录（供跨卷数据目录搬移使用）。
fn copy_dir_recursive(src: &Path, dst: &Path, research: bool) -> Result<usize, String> {
    litboard_db::validate_research_directory(src).map_err(|e| e.to_string())?.ok_or("源目录不存在")?;
    litboard_db::validate_research_directory(dst).map_err(|e| e.to_string())?;
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    let mut copied = 0;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if skip_moved_entry(&entry.file_name(), research) { continue; }
        let target = dst.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            copied += copy_dir_recursive(&entry.path(), &target, research)?;
        } else if kind.is_file() && litboard_db::research_file_exists(&entry.path()).map_err(|e| e.to_string())? {
            litboard_db::research_file_exists(&target).map_err(|e| e.to_string())?;
            fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
            copied += 1;
        } else { return Err("受管目录含特殊文件".into()); }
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
    litboard_db::validate_research_directory(from_dir).map_err(|e| e.to_string())?;
    litboard_db::validate_research_directory(to_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(to_dir).map_err(|e| e.to_string())?;
    let mut moved = Vec::new();
    for dir_name in MANAGED_CONFIG_DIRS {
        let src = from_dir.join(dir_name);
        if litboard_db::validate_research_directory(&src).map_err(|e| e.to_string())?.is_none() {
            continue;
        }
        let dst = to_dir.join(dir_name);
        litboard_db::validate_research_directory(&dst).map_err(|e| e.to_string())?;
        let keep = keep_source(&src);
        if keep || fs::rename(&src, &dst).is_err() {
            copy_dir_recursive(&src, &dst, *dir_name == "research")?;
            if !keep { fs::remove_dir_all(&src).map_err(|e| e.to_string())?; }
        }
        moved.push(dst);
    }
    Ok(moved)
}
