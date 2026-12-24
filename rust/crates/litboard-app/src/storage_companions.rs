//! 迁移默认会话、同步基线和其他应用自管文件，失败只回收刚创建的副本。
use litboard_assets::sha256_file;
use std::fs::{self, File, Metadata};
use std::path::{Path, PathBuf};

const CONFIG: &[&str] = &[
    "会话记录", "sync-history", "ocr", "csl-styles", "csl-local-styles", "bridge_config.json",
    "sync-base.json", "sync-base.json.bak", "sync-pins.json", "sync-pins.json.bak",
    "sync-asset-ledger.json", "sync-asset-ledger.json.bak",
];

/// 定位失败时撤回只在目标写入的凭据副本。
pub(super) fn discard_vault(cfg: &Path) -> Result<(),String> {
    let copy = cfg.join(".litboard-credentials.vault");
    if copy.is_file() { fs::remove_file(copy).map_err(|e| format!("清理凭据副本失败：{e}"))?; }
    Ok(())
}

/// 已独占创建的文件和目录，按相反顺序回收。
#[derive(Default)]
pub(super) struct Copies(Vec<(PathBuf, bool)>);

/// 只迁移约定清单，排除无关缓存和外部文件。
pub(super) fn stage(config: &Path, library: &Path, cfg: &Path, lib: &Path) -> Result<Copies, String> {
    let mut copies = Copies::default();
    if cfg != config {
        for name in CONFIG { copies.optional(&config.join(name), &cfg.join(name))?; }
    }
    if lib != library {
        copies.ledger(library, lib)?;
        copies.optional(&library.join("restore-backups"), &lib.join("restore-backups"))?;
    }
    Ok(copies)
}

/// 排除目录联接、符号链接及设备。
fn normal(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 { return false; }
    }
    meta.is_dir() || meta.is_file()
}

/// 统一文件错误为界面说明。
fn error(e: std::io::Error) -> String { e.to_string() }

impl Copies {
    /// 以 SQLite 一致性快照复制本库尝试台账。
    fn ledger(&mut self, library: &Path, lib: &Path) -> Result<(), String> {
        let from = library.join("enrich-attempts.sqlite");
        if !litboard_db::research_database_exists(&from).map_err(|e| e.to_string())? { return Ok(()); }
        let dest = lib.join("enrich-attempts.sqlite");
        litboard_db::copy_database(&from, &dest).map_err(|e| e.to_string())?;
        self.0.push((dest, false));
        Ok(())
    }

    /// 仅略过确实不存在的选配文件。
    fn optional(&mut self, from: &Path, to: &Path) -> Result<(), String> {
        match from.symlink_metadata() {
            Ok(meta) => self.copy(from, to, &meta),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// 独占创建目的地，逐个核对源和目标。
    fn copy(&mut self, from: &Path, to: &Path, meta: &Metadata) -> Result<(), String> {
        if !normal(meta) { return Err(format!("无法搬移链接或特殊文件：{}", from.display())); }
        if meta.is_dir() {
            fs::create_dir(to).map_err(error)?;
            self.0.push((to.into(), true));
            for entry in fs::read_dir(from).map_err(error)? {
                let entry = entry.map_err(error)?;
                if litboard_assets::paths::skip_moved_entry(&entry.file_name(), false) { continue; }
                let src = entry.path();
                self.copy(&src, &to.join(entry.file_name()), &src.symlink_metadata().map_err(error)?)?;
            }
            return Ok(());
        }
        let mut original = File::open(from).map_err(error)?;
        let mut target = File::create_new(to).map_err(error)?;
        self.0.push((to.into(), false));
        std::io::copy(&mut original, &mut target).map_err(error)?;
        target.sync_all().map_err(error)?;
        drop(target);
        if sha256_file(from)? != sha256_file(to)? { return Err(format!("副本校验失败：{}", to.display())); }
        Ok(())
    }

    /// 定位文件发布后保留副本。
    pub(super) fn commit(&mut self) { self.0.clear(); }
}

impl Drop for Copies {
    /// 只清理此次创建的文件与仍然为空的目录。
    fn drop(&mut self) {
        for (path, dir) in self.0.iter().rev() {
            if *dir { let _ = fs::remove_dir(path); }
            else { let _ = fs::remove_file(path); }
        }
    }
}
