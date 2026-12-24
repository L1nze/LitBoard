//! Zotero 受管资产复制与提交失败回滚。
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use crate::pdf_direct_import::{sanitize_item_dir_name, sha256_hex};

/// 本次导入独占创建的文件和目录。
pub(super) struct AssetWrites {
    files: Vec<PathBuf>,
    snapshots: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    committed: bool,
    attempt: String,
}

impl Default for AssetWrites {
    /// 生成本次复制独占标识。
    fn default() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let attempt = format!("{}-{time}-{}", std::process::id(), SERIAL.fetch_add(1, Ordering::Relaxed));
        Self { files: Vec::new(), snapshots: Vec::new(), dirs: Vec::new(), committed: false, attempt }
    }
}

impl AssetWrites {
    /// 提交成功后保留受管文件。
    pub(super) fn commit(&mut self) { self.committed = true; }

    /// 确保目录在已选受管根内并记录新目录。
    fn directory(&mut self, root: &Path, relative: &Path) -> Result<PathBuf, String> {
        let mut path = root.canonicalize().map_err(|e| e.to_string())?;
        for component in relative.components() {
            let std::path::Component::Normal(part) = component else { return Err("受管目录非法".into()) };
            path.push(part);
            match fs::create_dir(&path) {
                Ok(()) => self.dirs.push(path.clone()),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.to_string()),
            }
            if !path.is_dir() || path.canonicalize().map_err(|e| e.to_string())? != path {
                return Err("受管目录不可用或含重定向".into());
            }
        }
        Ok(path)
    }

    /// 写入内容寻址文件，冲突时保留已有文件。
    pub(super) fn store_bytes(&mut self, root: &Path, relative: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let dir = self.directory(root, relative)?;
        let ext = Path::new(name).extension().and_then(|v| v.to_str()).filter(|v| v.len() <= 12 && v.bytes().all(|b| b.is_ascii_alphanumeric()));
        let hash = sha256_hex(bytes);
        let stem = format!("{hash}-{}", self.attempt);
        let target = dir.join(ext.map_or_else(|| stem.clone(), |e| format!("{stem}.{e}")));
        match fs::File::create_new(&target) {
            Ok(mut file) => {
                self.files.push(target.clone());
                if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&target);
                    return Err(e.to_string());
                }
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if target.canonicalize().ok().as_ref() != Some(&target) || fs::read(&target).map_err(|e| e.to_string())? != bytes {
                    return Err("受管文件内容冲突".into());
                }
            }
            Err(e) => return Err(e.to_string()),
        }
        Ok(target)
    }

    /// 复制普通附件或完整网页快照。
    pub(super) fn store_attachment(&mut self, root: &Path, paper: &str, source: &Path, kind: &str, hash: &str) -> Result<PathBuf, String> {
        let relative = Path::new("synced-attachments/items").join(sanitize_item_dir_name(paper));
        if kind == "snapshot" && source.is_dir() {
            return self.store_snapshot(root, &relative, source, hash);
        }
        let bytes = fs::read(source).map_err(|e| e.to_string())?;
        if sha256_hex(&bytes) != hash { return Err("复制期间源文件内容已变化".into()); }
        self.store_bytes(root, &relative, source.file_name().and_then(|v| v.to_str()).unwrap_or_default(), &bytes)
    }

    /// 使用现有安全ZIP处理复制快照目录。
    fn store_snapshot(&mut self, root: &Path, relative: &Path, source: &Path, hash: &str) -> Result<PathBuf, String> {
        verify_snapshot_tree(source)?;
        let bytes = litboard_sync::pack_snapshot_dir(source).map_err(|e| e.to_string())?;
        if sha256_hex(&bytes) != hash { return Err("复制期间快照内容已变化".into()); }
        let dir = self.directory(root, relative)?;
        let target = dir.join(format!("snapshot-{hash}-{}", self.attempt));
        match fs::create_dir(&target) {
            Ok(()) => {
                self.snapshots.push(target.clone());
                if let Err(e) = litboard_sync::unpack_snapshot_zip_atomic(&bytes, &target) {
                    let _ = fs::remove_dir_all(&target);
                    return Err(e.to_string());
                }
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if target.canonicalize().ok().as_ref() != Some(&target) || asset_hash(&target, "snapshot")? != hash {
                    return Err("受管快照内容冲突".into());
                }
            }
            Err(e) => return Err(e.to_string()),
        }
        Ok(target)
    }
}

impl Drop for AssetWrites {
    /// 回滚未提交的文件，仅删除本次独占创建项。
    fn drop(&mut self) {
        if self.committed { return; }
        for path in &self.files { let _ = fs::remove_file(path); }
        for path in &self.snapshots { let _ = fs::remove_dir_all(path); }
        for path in self.dirs.iter().rev() { let _ = fs::remove_dir(path); }
    }
}

/// 计算普通附件或快照内容指纹。
pub(super) fn asset_hash(path: &Path, kind: &str) -> Result<String, String> {
    if kind == "snapshot" && path.is_dir() {
        verify_snapshot_tree(path)?;
        litboard_sync::pack_snapshot_dir(path).map(|b| sha256_hex(&b)).map_err(|e| e.to_string())
    } else { litboard_assets::sha256_file(path).map(|(hash, _)| hash) }
}

/// 拒绝快照目录中的链接和越界文件。
fn verify_snapshot_tree(path: &Path) -> Result<(), String> {
    let root = path.canonicalize().map_err(|e| e.to_string())?;
    let mut pending = vec![root];
    let mut count = 0usize;
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            count += 1;
            if count > litboard_sync::MAX_SNAPSHOT_FILES * 2 || kind.is_symlink() || path.canonicalize().ok().as_ref() != Some(&path) {
                return Err("快照目录超限或包含重定向文件".into());
            }
            if kind.is_dir() { pending.push(path); }
        }
    }
    Ok(())
}

/// 验证文件或快照目录存在。
pub(super) fn asset_exists(path: &Path, kind: &str) -> bool {
    path.is_file() || (kind == "snapshot" && path.is_dir())
}
