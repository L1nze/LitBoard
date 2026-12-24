//! 先校验和重绑暂存库，再归档旧库并切换。

use super::*;
use std::collections::HashMap;

/// 创建独占的临时恢复目录。
fn staging(parent: &Path) -> Result<PathBuf, String> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_err(error)?.as_nanos();
    let path = parent.join(format!(".restore-{}-{stamp}", std::process::id()));
    fs::create_dir(&path).map_err(error)?;
    Ok(path)
}

/// 解压并核验库文件及所有引用的对象。
fn unpack(root: &Path, id: &str, tmp: &Path) -> Result<SnapshotManifest, String> {
    component(id)?;
    let dir = root.join("snapshots").join(id);
    let manifest = load_manifest(&dir, id)?;
    let meta = &manifest.database;
    let gz = dir.join(&meta.file);
    if sha256_file(&gz)?.0 != meta.sha256 { return Err("snapshot gzip sha256 mismatch".into()); }
    let raw = tmp.join("litboard.sqlite");
    gunzip_file(&gz, &raw)?;
    if (!meta.db_sha256.is_empty() && sha256_file(&raw)?.0 != meta.db_sha256) || !quick_check_healthy(&raw) {
        return Err("snapshot sqlite integrity check failed".into());
    }
    for a in &manifest.assets {
        if sha256_file(&object(root, &a.hash))?.0 != a.hash {
            return Err(format!("snapshot asset hash mismatch: {}", a.name));
        }
    }
    Ok(manifest)
}

/// 在独立临时目录中验证快照。
pub fn verify_snapshot(root: &Path, id: &str) -> Result<SnapshotManifest, String> {
    let tmp = staging(&std::env::temp_dir())?;
    let result = unpack(root, id, &tmp);
    let _ = fs::remove_dir_all(tmp);
    result
}

/// 先在暂存库更新路径，再发布已验证的副本。
pub fn restore_snapshot(root: &Path, id: &str, library: &Path, config: &Path) -> Result<PathBuf, String> {
    restore_snapshot_with(root, id, library, config, || Ok(()))
}

/// 在已验证副本发布前执行同步状态保护。
pub fn restore_snapshot_with(root: &Path, id: &str, library: &Path, config: &Path,
    before_install: impl FnOnce() -> Result<(), String>) -> Result<PathBuf, String> {
    fs::create_dir_all(library).map_err(error)?;
    let tmp = staging(library)?;
    let result = (|| {
        let manifest = unpack(root, id, &tmp)?;
        let assets = config.join("restored-assets");
        fs::create_dir_all(&assets).map_err(error)?;
        let mut dest = assets.join(id);
        if dest.try_exists().map_err(error)? {
            dest = assets.join(format!("{id}-{}", tmp.file_name().unwrap_or_default().to_string_lossy()));
        }
        fs::create_dir(&dest).map_err(error)?;
        let result = restore_manifest_assets(root, &manifest.assets, &dest, &tmp)
            .and_then(|()| before_install())
            .and_then(|()| install_database(&tmp.join("litboard.sqlite"), library));
        if result.is_err() { let _ = fs::remove_dir_all(dest); }
        result
    })();
    let _ = fs::remove_dir_all(tmp);
    result
}

/// 生成恢复路径，拒绝清单路径越界及碰撞。
fn destination(dir: &Path, a: &SnapshotAssetEntry) -> Result<(PathBuf, PathBuf), String> {
    if !a.rel_path.is_empty() {
        component(&a.paper_id)?;
        component(&a.item_id)?;
        let base = dir.join("assets").join(&a.paper_id).join(&a.item_id);
        let mut file = base.clone();
        for part in a.rel_path.split(['/', '\\']) {
            component(part)?;
            file.push(part);
        }
        fs::create_dir_all(file.parent().ok_or("快照路径无效")?).map_err(error)?;
        return Ok((file, base));
    }
    let name = a.name.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or("asset.bin");
    component(name)?;
    let mut path = dir.join(name);
    if path.try_exists().map_err(error)? && sha256_file(&path)?.0 != a.hash {
        path = dir.join(format!("{}-{name}", a.hash));
    }
    Ok((path.clone(), path))
}

/// 校验每个恢复文件，只在匹配实体上写回路径。
fn restore_manifest_assets(root: &Path, entries: &[SnapshotAssetEntry], dir: &Path, tmp: &Path) -> Result<(), String> {
    let mut files = HashMap::new();
    let mut notes = HashMap::new();
    for a in entries {
        let (dst, target) = destination(dir, a)?;
        if !dst.try_exists().map_err(error)? { fs::copy(object(root, &a.hash), &dst).map_err(error)?; }
        if sha256_file(&dst)?.0 != a.hash { return Err(format!("恢复文件校验失败：{}", a.name)); }
        let path = target.to_str().ok_or("恢复路径编码无效")?.to_owned();
        if let Some(i) = a.asset_index {
            notes.insert((a.note_id.as_str(), i), path);
        } else {
            files.insert((a.paper_id.as_str(), a.item_id.as_str(), a.kind == "annotation"), path);
        }
    }
    let mut db = LibraryDb::open(tmp).map_err(error)?;
    let (mut ws, base) = db.load_state_with_signatures().map_err(error)?;
    rebind(&mut ws, files, notes)?;
    db.save_state(ws, Some(&base)).and_then(|r| r.into_result()).map_err(error)?;
    db.checkpoint_wal().map_err(error)?;
    Ok(())
}

/// 同步附件、批注图片与笔记资产路径。
fn rebind<'a>(ws: &'a mut litboard_model::WorkspaceSnapshot, mut files: HashMap<(&'a str, &'a str, bool), String>,
    mut notes: HashMap<(&'a str, usize), String>) -> Result<(), String> {
    for p in &mut ws.papers {
        let id = p.id.as_str();
        for a in &mut p.attachments {
            if let Some(path) = files.remove(&(id, a.id.as_str(), false)) { a.path = path; }
        }
        for a in &mut p.pdf_annotations {
            if let Some(path) = files.remove(&(id, a.id.as_str(), true)) { a.image_path = Some(path); }
        }
    }
    for n in &mut ws.notes {
        for (i, a) in n.assets.iter_mut().flatten().enumerate() {
            if let Some(path) = notes.remove(&(n.id.as_str(), i)) { a.path = path; }
        }
    }
    if !files.is_empty() || !notes.is_empty() { return Err("备份资产与库记录不匹配".into()); }
    Ok(())
}

/// 安装已关闭的完整库，失败时按相反顺序回滚。
pub fn install_database(source: &Path, library: &Path) -> Result<PathBuf, String> {
    if !quick_check_healthy(source) { return Err("恢复库未通过完整性校验".into()); }
    let token = SystemTime::now().duration_since(UNIX_EPOCH).map_err(error)?.as_nanos();
    let db = library.join("litboard.sqlite");
    let mut moved = Vec::new();
    let result = (|| {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let old = library.join(format!("litboard.sqlite{suffix}"));
            if !old.try_exists().map_err(error)? { continue; }
            let dst = library.join(format!("litboard.sqlite.corrupt-{token}{suffix}"));
            if dst.try_exists().map_err(error)? { return Err("隔离文件已存在".to_owned()); }
            fs::rename(&old, &dst).map_err(error)?;
            moved.push((old, dst));
        }
        fs::rename(source, &db).map_err(error)
    })();
    if let Err(mut reason) = result {
        for (old, dst) in moved.iter().rev() {
            if let Err(e) = fs::rename(dst, old) { reason.push_str(&format!("，回滚失败：{e}")); }
        }
        return Err(reason);
    }
    Ok(db)
}
