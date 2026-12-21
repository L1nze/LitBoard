//! 校验副本与定位文件后再切换文献库。

use super::*;
use litboard_assets::{MANAGED_CONFIG_DIRS, rebase_workspace_paths, sha256_file};
use std::fs;

/// 记录新建的目标，失败时只清理本次复制的内容。
#[derive(Default)]
struct Copies {
    dirs: Vec<PathBuf>,
    database: Option<PathBuf>,
    committed: bool,
}

impl Drop for Copies {
    /// 回收未发布的副本。
    fn drop(&mut self) {
        if self.committed { return; }
        for dir in &self.dirs { let _ = fs::remove_dir_all(dir); }
        if let Some(root) = &self.database {
            for name in ["litboard.sqlite", "litboard.sqlite-wal", "litboard.sqlite-shm"] {
                let _ = fs::remove_file(root.join(name));
            }
        }
    }
}

/// 统一返回复制错误。
fn error(e: impl ToString) -> String { e.to_string() }

/// 递归复制并逐文件核验内容，拒绝链接逸出。
fn copy_tree(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.symlink_metadata().map_err(error)?.is_dir() { return Err(format!("受管目录异常：{}", src.display())); }
    for item in fs::read_dir(src).map_err(error)? {
        let item = item.map_err(error)?;
        let kind = item.file_type().map_err(error)?;
        let target = dst.join(item.file_name());
        if kind.is_dir() {
            if !target.try_exists().map_err(error)? { fs::create_dir(&target).map_err(error)?; }
            if !target.symlink_metadata().map_err(error)?.is_dir() { return Err("目标目录冲突".into()); }
            copy_tree(&item.path(), &target)?;
        } else if kind.is_file() {
            if src.file_name().is_some_and(|n| n == "research") && copy_research(&item.path(), &target)? { continue; }
            if !target.try_exists().map_err(error)? { fs::copy(item.path(), &target).map_err(error)?; }
            if !target.symlink_metadata().map_err(error)?.is_file() || sha256_file(&item.path())? != sha256_file(&target)? {
                return Err(format!("目标文件冲突或校验失败：{}", target.display()));
            }
        } else { return Err(format!("受管目录含特殊文件：{}", item.path().display())); }
    }
    Ok(())
}

/// 在线复制调研库，不复制热库的日志和共享内存。
fn copy_research(src: &Path, dst: &Path) -> Result<bool, String> {
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    match name {
        "research.db" | "vec.db" => litboard_db::copy_database(src, dst).map_err(error)?,
        "research.db-wal" | "research.db-shm" | "vec.db-wal" | "vec.db-shm" => {}
        _ => return Ok(false),
    }
    Ok(true)
}

/// 确认重写后的受管文件存在。
fn verify_assets(ws: &WorkspaceSnapshot, root: &Path) -> Result<(), String> {
    let check = |s: &str| {
        let path = Path::new(s);
        if path.starts_with(root) && (path.components().any(|c| c == std::path::Component::ParentDir)
            || !path.try_exists().map_err(error)?) {
            return Err(format!("目标资产不可用：{s}"));
        }
        Ok(())
    };
    for paper in &ws.papers {
        check(&paper.pdf_path)?;
        for a in &paper.attachments { check(&a.path)?; }
        for image in paper.pdf_annotations.iter().filter_map(|a| a.image_path.as_deref()) { check(image)?; }
    }
    for asset in ws.notes.iter().flat_map(|n| n.assets.iter().flatten()) { check(&asset.path)?; }
    Ok(())
}

impl Copies {
    /// 仅复制受管目录，外部链接文件保持原路径。
    fn managed(&mut self, from: &Path, to: &Path, include_research: bool) -> Result<(), String> {
        for &name in MANAGED_CONFIG_DIRS {
            if !include_research && name == "research" { continue; }
            let src = from.join(name);
            if !src.try_exists().map_err(error)? { continue; }
            let target = to.join(name);
            if !self.dirs.contains(&target) {
                fs::create_dir(&target).map_err(|e| format!("创建 {} 失败：{e}", target.display()))?;
                self.dirs.push(target.clone());
            }
            copy_tree(&src, &target)?;
        }
        Ok(())
    }
}

/// 检查目标为空且不与当前数据交叉。
fn prepare_dir(target: &Path, cfg: &Path, lib: &Path) -> Result<(), String> {
    if !target.is_absolute() || target.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("请选择有效的绝对路径".into());
    }
    for source in [cfg, lib] {
        if target.starts_with(source) || source.starts_with(target) { return Err("数据目录不可相互嵌套".into()); }
    }
    fs::create_dir_all(target).map_err(error)?;
    if fs::read_dir(target).map_err(error)?.next().is_some() { return Err("目标目录非空".into()); }
    Ok(())
}

impl WorkspaceService {
    /// 尚未创建主库时单独迁移受管配置。
    pub fn move_unbound_config(old: &Path, new: &Path, lib: &Path) -> Result<usize, String> {
        if old == new { return Ok(0); }
        if lib.join("litboard.sqlite-wal").try_exists().map_err(error)? { return Err("文献库残留日志，请先恢复".into()); }
        prepare_dir(new, old, lib)?;
        let mut copies = Copies::default();
        copies.managed(old, new, true)?;
        copies.committed = true;
        for dir in &copies.dirs {
            if let Some(name) = dir.file_name() { let _ = fs::remove_dir_all(old.join(name)); }
        }
        Ok(copies.dirs.len())
    }

    /// 搬移配置目录，成功后清理已复制的原件。
    pub fn move_config_dir(&mut self, cfg: &Path) -> Result<usize, String> {
        let old = self.config_dir.clone();
        let count = self.move_data_dirs_with(cfg, &self.library_dir.clone(), || Ok(()))?;
        if old != cfg {
            for name in MANAGED_CONFIG_DIRS {
                if cfg.join(name).is_dir() { let _ = fs::remove_dir_all(old.join(name)); }
            }
        }
        Ok(count)
    }

    /// 验证目标库和资产后，提交定位文件并切换连接。
    pub fn move_data_dirs_with(&mut self, cfg: &Path, lib: &Path, publish: impl FnOnce() -> Result<(), String>)
        -> Result<usize, String>
    {
        let (config_changed, library_changed) = (cfg != self.config_dir, lib != self.library_dir);
        if config_changed { prepare_dir(cfg, &self.config_dir, &self.library_dir)?; }
        if library_changed { prepare_dir(lib, &self.config_dir, &self.library_dir)?; }
        self.save_incremental().and_then(SaveReceipt::into_result).map_err(error)?;
        let version = self.data_version().map_err(error)?;
        let mut copies = Copies::default();
        let mut candidate = self.copy_library(cfg, lib, &mut copies)?;
        let count = self.relocate_assets(&mut candidate, &mut copies)?;
        if self.data_version().map_err(error)? != version { return Err("复制期间原库发生变化，请重试".into()); }
        if count > 0 { candidate.persist_paths()?; }
        let result = self.verify_and_publish(&candidate, version, publish);
        if let Err(err) = result {
            if !library_changed && count > 0 {
                candidate.workspace = self.workspace.clone();
                candidate.persist_paths().map_err(|e| format!("{err}，路径回滚失败：{e}"))?;
            }
            return Err(err);
        }
        copies.committed = true;
        *self = candidate;
        Ok(count)
    }

    /// 创建一致性副本，拒绝并发提交造成的偏差。
    fn copy_library(&self, cfg: &Path, lib: &Path, copies: &mut Copies) -> Result<Self, String> {
        if self.library_dir != lib {
            fs::File::create_new(lib.join("litboard.sqlite")).map_err(error)?;
            copies.database = Some(lib.to_owned());
            self.db_ref().map_err(error)?.vacuum_into(&lib.join("litboard.sqlite")).map_err(error)?;
        }
        let candidate = Self::open(cfg, lib).map_err(error)?;
        if candidate.base_signatures != self.base_signatures { return Err("原库与副本不一致，请重新打开后重试".into()); }
        Ok(candidate)
    }

    /// 分别迁移独立库目录与配置目录中的资产。
    fn relocate_assets(&self, candidate: &mut Self, copies: &mut Copies) -> Result<usize, String> {
        let (cfg, lib) = (&candidate.config_dir, &candidate.library_dir);
        let mut count = 0;
        if lib != &self.library_dir && (self.library_dir != self.config_dir || cfg == &self.config_dir) {
            copies.managed(&self.library_dir, lib, self.library_dir != self.config_dir)?;
            count += rebase_workspace_paths(&mut candidate.workspace, &self.library_dir, lib);
        }
        if cfg != &self.config_dir {
            copies.managed(&self.config_dir, cfg, true)?;
            count += rebase_workspace_paths(&mut candidate.workspace, &self.config_dir, cfg);
        } else if lib != &self.library_dir && self.library_dir != self.config_dir {
            copies.managed(&self.config_dir, lib, false)?;
            count += rebase_workspace_paths(&mut candidate.workspace, &self.config_dir, lib);
        }
        if cfg != &self.config_dir { verify_assets(&candidate.workspace, cfg)?; }
        if lib != &self.library_dir { verify_assets(&candidate.workspace, lib)?; }
        Ok(count)
    }

    /// 将路径变更作为单次事务写入。
    fn persist_paths(&mut self) -> Result<(), String> {
        let db = self.db.as_mut().ok_or("数据库已关闭")?;
        self.base_signatures = db.save_rebased(&self.workspace, &self.base_signatures).map_err(error)?;
        Ok(())
    }

    /// 重读并校验目标库，再写入定位信息。
    fn verify_and_publish(&self, next: &Self, version: i64, publish: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let check = Self::open(&next.config_dir, &next.library_dir).map_err(error)?;
        if check.base_signatures != next.base_signatures { return Err("目标库重读校验失败".into()); }
        if next.library_dir != self.library_dir && self.data_version().map_err(error)? != version {
            return Err("复制期间原库发生变化，请重试".into());
        }
        publish()
    }
}
