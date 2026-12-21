//! 从一致的主库副本归档附件、批注截图和笔记图片。

use super::*;
use litboard_model::WorkspaceSnapshot;

/// 将数据库和文件清单写入暂存目录。
pub(super) fn build(db: &LibraryDb, root: &Path, tmp: &Path, id: &str, created_at: i64) -> Result<SnapshotManifest, String> {
    let raw = tmp.join("litboard.sqlite");
    db.vacuum_into(&raw).map_err(error)?;
    let ws = LibraryDb::open(tmp).and_then(|db| db.load_state()).map_err(error)?;
    let (db_sha256, db_size) = sha256_file(&raw)?;
    let gz = tmp.join(DB_GZ_NAME);
    gzip_file(&raw, &gz)?;
    fs::remove_file(raw).map_err(error)?;
    let (sha256, size) = sha256_file(&gz)?;
    let manifest = SnapshotManifest {
        version: 2, snapshot_id: id.into(), created_at,
        database: SnapshotDbMeta { file: DB_GZ_NAME.into(), size, sha256, db_size, db_sha256 },
        assets: collect(root, &ws)?,
    };
    fs::write(tmp.join("manifest.json"), serde_json::to_vec_pretty(&manifest).map_err(error)?).map_err(error)?;
    Ok(manifest)
}

/// 归档工作区中可用的本机文件。
fn collect(root: &Path, ws: &WorkspaceSnapshot) -> Result<Vec<SnapshotAssetEntry>, String> {
    let mut out = Vec::new();
    for p in &ws.papers {
        let pid = p.id.as_str();
        for att in &p.attachments {
            let item = SnapshotAssetEntry {
                paper_id: pid.into(), item_id: att.id.as_str().into(), name: att.file_name.clone(),
                kind: "attachment".into(), sub_kind: att.kind.clone(), ..Default::default()
            };
            let path = Path::new(&att.path);
            if att.kind == "snapshot" && path.is_dir() {
                directory(root, path, path, &item, &mut out)?;
            } else { store(root, path, item, &mut out)?; }
        }
        for ann in &p.pdf_annotations {
            if let Some(path) = &ann.image_path {
                let item = SnapshotAssetEntry { paper_id: pid.into(), item_id: ann.id.clone(),
                    kind: "annotation".into(), sub_kind: "snapshot".into(), ..Default::default() };
                store(root, Path::new(path), item, &mut out)?;
            }
        }
    }
    note_assets(root, ws, &mut out)?;
    Ok(out)
}

/// 保留笔记标识和图片顺序。
fn note_assets(root: &Path, ws: &WorkspaceSnapshot, out: &mut Vec<SnapshotAssetEntry>) -> Result<(), String> {
    for n in &ws.notes {
        for (i, a) in n.assets.iter().flatten().enumerate() {
            let item = SnapshotAssetEntry {
                paper_id: "_notes".into(), item_id: format!("{}-{i}", n.id), name: a.file_name.clone(),
                kind: "note".into(), sub_kind: "image".into(), note_id: n.id.clone(), asset_index: Some(i),
                ..Default::default()
            };
            store(root, Path::new(&a.path), item, out)?;
        }
    }
    Ok(())
}

/// 逐文件归档网页快照并保留相对层级。
fn directory(root: &Path, base: &Path, dir: &Path, item: &SnapshotAssetEntry, out: &mut Vec<SnapshotAssetEntry>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(error)? {
        let entry = entry.map_err(error)?;
        let kind = entry.file_type().map_err(error)?;
        let path = entry.path();
        if kind.is_dir() {
            directory(root, base, &path, item, out)?;
        } else if kind.is_file() {
            let mut file = item.clone();
            file.rel_path = path.strip_prefix(base).map_err(error)?.to_string_lossy().replace('\\', "/");
            file.name = entry.file_name().to_string_lossy().into_owned();
            store(root, &path, file, out)?;
        }
    }
    Ok(())
}

/// 已有对象也必须通过哈希校验。
fn store(root: &Path, path: &Path, mut entry: SnapshotAssetEntry, out: &mut Vec<SnapshotAssetEntry>) -> Result<(), String> {
    if path.as_os_str().is_empty() || !path.try_exists().map_err(error)? { return Ok(()); }
    let (hash, size) = sha256_file(path)?;
    let dst = object(root, &hash);
    store_content_object(path, &dst)?;
    if sha256_file(&dst)?.0 != hash { return Err(format!("备份对象校验失败：{hash}")); }
    if entry.name.is_empty() { entry.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned(); }
    entry.archive_path = format!("objects/{}/{hash}", &hash[..2]);
    entry.hash = hash;
    entry.size = size;
    out.push(entry);
    Ok(())
}
