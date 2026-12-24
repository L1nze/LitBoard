//! 单份更新索引，限定本地文件并在重开时复核。
use super::update_download::{Receipt, ReleaseAsset, expected_hash, download_receipt};
use super::identity::{candidates, stable_version};
use super::{APP_CURRENT_VERSION, compare_semver};
use litboard_net::{CancelToken, UrlPolicy};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(serde::Serialize, serde::Deserialize)]
struct Index {
    tag: String,
    name: String,
    hash: String,
    bytes: u64,
}

/// 仅使用普通目录，拒绝跳转点。
fn directory(parent: &Path, child: &str, create: bool) -> Option<PathBuf> {
    let path = parent.join(child);
    if create && !path.exists() { fs::create_dir(&path).ok()?; }
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_dir() { return None; }
    #[cfg(windows)]
    if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 { return None; }
    Some(path)
}

/// 限定索引及附件的独立缓存目录。
pub(super) fn root(config: &Path, create: bool) -> Option<PathBuf> {
    let updates = directory(&config.canonicalize().ok()?, "updates", create)?;
    directory(&updates, "verified", create)
}

/// 读取有限长度的本地索引。
fn read_index(root: &Path) -> Option<Index> {
    let path = root.join("state.json");
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 4096 { return None; }
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(4097).read_to_end(&mut bytes).ok()?;
    let index: Index = serde_json::from_slice(&bytes).ok()?;
    let version = stable_version(&index.tag)?;
    if !candidates(version, None).any(|name| name == index.name) { return None; }
    Some(index)
}

/// 清理已登记的旧文件，保留未知内容。
fn remove_package(root: &Path, old: &Index) {
    let Some(dir) = directory(root, &old.tag, false) else { return };
    let file = dir.join(&old.name);
    if file.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() == old.bytes) {
        let _ = fs::remove_file(file);
        let _ = fs::remove_dir(dir);
    }
}

/// 重开时验证版本、形态和完整文件摘要。
pub(super) fn restore(config: &Path, portable: bool) -> Option<Receipt> {
    let root = root(config, false)?;
    let index = read_index(&root)?;
    if !compare_semver(&index.tag, APP_CURRENT_VERSION).is_gt() {
        remove_package(&root, &index);
        let _ = fs::remove_file(root.join("state.json"));
        return None;
    }
    let path = directory(&root, &index.tag, false)?.join(&index.name);
    let receipt = Receipt { path, expected: index.hash, tag: index.tag, trusted: false };
    if receipt.portable() != portable || receipt.path.metadata().ok()?.len() != index.bytes { return None; }
    receipt.checked_file().ok()?;
    Some(receipt)
}

/// 原子记录校验结果后清理旧包。
pub(super) fn save(root: &Path, receipt: &Receipt) -> Result<(), String> {
    let old = read_index(root);
    let index = Index {
        tag: receipt.tag.clone(), hash: receipt.expected.clone(),
        name: receipt.name().to_owned(), bytes: receipt.path.metadata().map_err(|e| e.to_string())?.len(),
    };
    let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut tmp, &index).map_err(|e| e.to_string())?;
    tmp.flush().and_then(|_| tmp.as_file().sync_all()).map_err(|e| e.to_string())?;
    tmp.persist(root.join("state.json")).map_err(|e| e.to_string())?;
    if let Some(old) = old && (old.tag != index.tag || old.name != index.name) {
        remove_package(root, &old);
    }
    Ok(())
}

/// 仅复用与官方摘要一致的已校验包。
pub(crate) fn fetch(asset: &ReleaseAsset, config: &Path, cached: Option<Receipt>, cancel: &CancelToken) -> Result<Receipt, String> {
    let tag = asset.official_tag()?;
    let root = root(config, true).ok_or("更新缓存目录不可用")?;
    let dir = directory(&root, tag, true).ok_or("更新版本目录不可用")?;
    let hash = expected_hash(asset, false)?;
    if let Some(mut receipt) = cached && receipt.matches(asset) && receipt.path == dir.join(&asset.name)
        && receipt.expected == hash && receipt.checked_file().is_ok() {
        receipt.trusted = true;
        return Ok(receipt);
    }
    let mut asset = asset.clone();
    asset.digest = Some(format!("sha256:{hash}"));
    let receipt = download_receipt(&asset, &dir, UrlPolicy::PublicHttpsOnly, cancel)?;
    save(&root, &receipt)?;
    Ok(receipt)
}
