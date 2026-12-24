//! 校验副本与定位文件后再切换文献库。

use super::*;
use litboard_assets::paths::{LIBRARY_ATTACHMENT_DIRS, keep_source, rebase_library_attachment_paths, skip_moved_entry};
use litboard_assets::{MANAGED_CONFIG_DIRS, rebase_workspace_paths, sha256_file};
use litboard_db::{research_database_exists, research_file_exists, validate_research_directory};
use std::fs;
use std::io::ErrorKind;

#[path = "relocate_backups.rs"]
mod backups;
#[path = "relocate_research.rs"]
mod research;
use research::ResearchCopy;

/// 记录新建的目标，失败时只清理本次复制的内容。
#[derive(Default)]
struct Copies {
    dirs: Vec<PathBuf>,
    backups: Vec<PathBuf>,
    database: Option<PathBuf>,
    research: ResearchCopy,
    committed: bool,
}

impl Drop for Copies {
    /// 回收未发布的副本。
    fn drop(&mut self) {
        if self.committed { return; }
        for path in &self.backups { let _ = fs::remove_file(path); }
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
fn copy_tree(src: &Path, dst: &Path, research: bool) -> Result<(), String> {
    validate_research_directory(src).map_err(error)?.ok_or("源资产目录不存在")?;
    validate_research_directory(dst).map_err(error)?.ok_or("目标资产目录不存在")?;
    for item in fs::read_dir(src).map_err(error)? {
        let item = item.map_err(error)?;
        let name = item.file_name();
        if skip_moved_entry(&name, research) { continue; }
        let target = dst.join(&name);
        let kind = item.file_type().map_err(error)?;
        if kind.is_dir() {
            match fs::create_dir(&target) {
                Ok(()) => {},
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {},
                Err(err) => return Err(error(err)),
            }
            copy_tree(&item.path(), &target, research)?;
        } else if kind.is_file() {
            copy_file(&item.path(), &target)?;
        } else { return Err(format!("受管目录含特殊文件：{}", item.path().display())); }
    }
    Ok(())
}

/// 已有同名资产只允许通过内容核验复用。
fn copy_file(src: &Path, dst: &Path) -> Result<(), String> {
    if !research_file_exists(src).map_err(error)? { return Err("源资产不存在".into()); }
    if !research_file_exists(dst).map_err(error)? {
        match fs::File::create_new(dst) {
            Ok(mut output) => {
                let mut input = fs::File::open(src).map_err(error)?;
                std::io::copy(&mut input, &mut output).map_err(error)?;
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {},
            Err(err) => return Err(error(err)),
        }
    }
    if !research_file_exists(dst).map_err(error)? || sha256_file(src)? != sha256_file(dst)? {
        return Err(format!("目标文件冲突或校验失败：{}", dst.display()));
    }
    Ok(())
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
            self.asset_directory(from, to, name)?;
        }
        Ok(())
    }

    /// 将受管资产目录合入已校验的目标。
    fn asset_directory(&mut self, from: &Path, to: &Path, name: &str) -> Result<(), String> {
        let src = from.join(name);
        if validate_research_directory(&src).map_err(error)?.is_none() { return Ok(()); }
        let target = to.join(name);
        if !self.dirs.contains(&target) {
            fs::create_dir(&target).map_err(|e| format!("创建 {} 失败：{e}", target.display()))?;
            self.dirs.push(target.clone());
        }
        copy_tree(&src, &target, name == "research")
    }
}

/// 检查目标为空且不与当前数据交叉。
fn prepare_dir(target: &Path, cfg: &Path, lib: &Path) -> Result<(), String> {
    if !target.is_absolute() || target.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("请选择有效的绝对路径".into());
    }
    let resolved = canonical_location(target)?;
    for source in [cfg, lib] {
        let source = canonical_location(source)?;
        if resolved.starts_with(&source) || source.starts_with(&resolved) { return Err("数据目录不可相互嵌套".into()); }
    }
    fs::create_dir_all(target).map_err(error)?;
    if fs::read_dir(target).map_err(error)?.next().is_some() { return Err("目标目录非空".into()); }
    Ok(())
}

/// 解析已存在路径或递归拼接待创建目录的规范路径。
fn canonical_location(path: &Path) -> Result<PathBuf, String> {
    if let Some(canonical) = validate_research_directory(path).map_err(error)? { return Ok(canonical); }
    let parent = path.parent().ok_or("数据目录缺少根路径")?;
    let name = path.file_name().ok_or("无效数据目录")?;
    Ok(canonical_location(parent)?.join(name))
}

/// 拒绝不同来源根目录重叠，避免受管子树中再次复制主库。
fn validate_source_roots(cfg: &Path, lib: &Path) -> Result<(), String> {
    let (cfg, lib) = (canonical_location(cfg)?, canonical_location(lib)?);
    if cfg != lib && (cfg.starts_with(&lib) || lib.starts_with(&cfg)) {
        return Err("原配置目录与文献库目录互相嵌套，无法安全搬移".into());
    }
    Ok(())
}

/// 确认来源目录无重叠且旧调研库已经迁移至根目录。
fn verify_move_sources(cfg: &Path, lib: &Path) -> Result<(), String> {
    validate_source_roots(cfg, lib)?;
    let root_exists = research_database_exists(&lib.join("research.db")).map_err(error)?;
    for root in [cfg, lib] {
        let old = root.join("research");
        if !research_database_exists(&old.join("research.db")).map_err(error)? { continue; }
        if !root_exists || !research_file_exists(&lib.join(litboard_db::RESEARCH_MIGRATION_RECORD)).map_err(error)?
            || !research_file_exists(&old.join("research.db.litboard-owner.json")).map_err(error)? {
            return Err("旧调研库尚未完成根目录迁移，请先处理旧库归属或数据冲突".into());
        }
    }
    Ok(())
}

impl WorkspaceService {
    /// 尚未创建主库时单独迁移受管配置。
    pub fn move_unbound_config(old: &Path, new: &Path, lib: &Path) -> Result<usize, String> {
        if old == new { return Ok(0); }
        verify_move_sources(old, lib)?;
        if lib.join("litboard.sqlite-wal").try_exists().map_err(error)? { return Err("文献库残留日志，请先恢复".into()); }
        prepare_dir(new, old, lib)?;
        let mut copies = Copies::default();
        copies.managed(old, new, true)?;
        copies.committed = true;
        for dir in &copies.dirs {
            if let Some(name) = dir.file_name() && !keep_source(&old.join(name)) { let _ = fs::remove_dir_all(old.join(name)); }
        }
        Ok(copies.dirs.len())
    }

    /// 搬移配置目录，成功后清理已复制的原件。
    pub fn move_config_dir(&mut self, cfg: &Path) -> Result<usize, String> {
        let old = self.config_dir.clone();
        let count = self.move_data_dirs_with(cfg, &self.library_dir.clone(), || Ok(()))?;
        if old != cfg {
            for name in MANAGED_CONFIG_DIRS {
                if cfg.join(name).is_dir() && !keep_source(&old.join(name)) { let _ = fs::remove_dir_all(old.join(name)); }
            }
        }
        Ok(count)
    }

    /// 验证目标库和资产后，提交定位文件并切换连接。
    pub fn move_data_dirs_with(&mut self, cfg: &Path, lib: &Path, publish: impl FnOnce() -> Result<(), String>)
        -> Result<usize, String>
    {
        let (config_changed, library_changed) = (cfg != self.config_dir, lib != self.library_dir);
        if config_changed || library_changed { verify_move_sources(&self.config_dir, &self.library_dir)?; }
        if config_changed { prepare_dir(cfg, &self.config_dir, &self.library_dir)?; }
        if library_changed { prepare_dir(lib, &self.config_dir, &self.library_dir)?; }
        self.save_incremental().and_then(SaveReceipt::into_result).map_err(error)?;
        let version = self.data_version().map_err(error)?;
        let mut copies = Copies::default();
        let mut candidate = self.copy_library(cfg, lib, &mut copies)?;
        let count = self.relocate_assets(&mut candidate, &mut copies)?;
        if self.data_version().map_err(error)? != version { return Err("复制期间原库发生变化，请重试".into()); }
        if count > 0 { candidate.persist_paths()?; }
        let result = self.verify_and_publish(&candidate, version, || {
            copies.research.verify()?;
            publish()
        });
        if let Err(err) = result {
            if !library_changed && count > 0 {
                candidate.workspace = self.workspace.clone();
                candidate.persist_paths().map_err(|e| format!("{err}，路径回滚失败：{e}"))?;
            }
            return Err(err);
        }
        copies.research.commit();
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
            copies.research = ResearchCopy::copy(&self.library_dir, lib)?;
            copies.copy_backups(&self.library_dir, lib)?;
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
        if lib != &self.library_dir {
            for name in LIBRARY_ATTACHMENT_DIRS { copies.asset_directory(&self.library_dir, lib, name)?; }
            count += rebase_library_attachment_paths(&mut candidate.workspace, &self.library_dir, lib);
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
