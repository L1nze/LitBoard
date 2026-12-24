//! 笔记内嵌资产复用常规附件的上传、核验和下载流程。

use super::*;
use litboard_protocol::{NoteAssetSnapshot, NoteSnapshot};

/// 遍历笔记内嵌资产，逐项分配文件名并同步。
pub(super) fn sync_note_assets<T: WebDavTransport>(transport: &mut T, note: &mut NoteSnapshot,
    ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport) -> Result<(), SyncError> {
    let (id, paper_id) = (&note.id, &note.paper_id);
    let mut used_names = BTreeSet::new();
    for (index, asset) in note.assets.iter_mut().flatten().enumerate() {
        let name = unique_asset_name(asset, index, &mut used_names);
        sync_note_asset(transport, id, paper_id, asset, &name, ctx, report)?;
    }
    Ok(())
}

/// 为笔记资产分配安全文件名，忽略大小写避免重名。
fn unique_asset_name(asset: &NoteAssetSnapshot, index: usize, used: &mut BTreeSet<String>) -> String {
    let base = safe_file_name(&asset.file_name, &asset.cloud_name, "asset.bin");
    if used.insert(base.to_lowercase()) { return base; }
    let ext = file_extension(&base, "");
    let stem = Path::new(&base).file_stem().and_then(|s| s.to_str()).unwrap_or(&base);
    let mut suffix = index;
    loop {
        let name = format!("{stem}-{suffix}{ext}");
        if used.insert(name.to_lowercase()) { return name; }
        suffix += 1;
    }
}

/// 同步单个笔记资产并回填云端哈希与大小。
fn sync_note_asset<T: WebDavTransport>(transport: &mut T, note_id: &str, paper_id: &str,
    asset: &mut NoteAssetSnapshot, name: &str, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport) -> Result<(), SyncError> {
    let mut hash = (!asset.cloud_hash.is_empty()).then(|| asset.cloud_hash.clone());
    let mut size = asset.cloud_size.map(Some);
    let folder = sanitize_seg(note_id);
    let legacy_source = asset_identity::legacy_note(ctx, note_id, &asset.cloud_name);
    let mut file = FileRef {
        paper_id, asset_id: note_id, is_snapshot: false, local_path: &mut asset.path,
        cloud_name: &mut asset.cloud_name, cloud_hash: &mut hash, cloud_size: &mut size,
        sync_signature: None, legacy_source, default_cloud: format!("notes/{folder}/{name}"),
        target_path: ctx.config_dir.join("note-assets").join(folder).join(name),
        content_type: "application/octet-stream",
    };
    sync_single_file(transport, &mut file, ctx, report)?;
    asset.cloud_hash = hash.unwrap_or_default();
    asset.cloud_size = size.flatten();
    Ok(())
}
