//! 网页快照目录确定性无压缩（STORE）ZIP 打包与防越界原子解压。

use crate::SyncError;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

/// 单份快照最大解压字节数（256 MiB）。
pub const MAX_SNAPSHOT_UNPACK_BYTES: u64 = 256 * 1024 * 1024;
/// 单份快照最大文件条目数。
pub const MAX_SNAPSHOT_FILES: usize = 2000;

/// 计算字节切片的 SHA-256 小写十六进制摘要。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// 枚举快照目录中的普通文件并返回排序后的 `(相对路径, 绝对路径, 大小, mtime_ms)`。
fn collect_dir_entries(dir: &Path) -> Result<Vec<(String, PathBuf, u64, u64)>, SyncError> {
    let mut out = Vec::new();
    let mut total_bytes = 0u64;
    walk_dir_recursive(dir, "", &mut out, &mut total_bytes)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// 深度优先遍历目录收集文件元数据并校验文件数与体积上限。
fn walk_dir_recursive(
    current: &Path,
    prefix: &str,
    out: &mut Vec<(String, PathBuf, u64, u64)>,
    total_bytes: &mut u64,
) -> Result<(), SyncError> {
    let entries = fs::read_dir(current).map_err(|e| SyncError::Storage(e.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|e| SyncError::Storage(e.to_string()))?;
        let ftype = entry.file_type().map_err(|e| SyncError::Storage(e.to_string()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        let abs = entry.path();
        if ftype.is_dir() {
            walk_dir_recursive(&abs, &rel, out, total_bytes)?;
        } else if ftype.is_file() {
            let meta = fs::metadata(&abs).map_err(|e| SyncError::Storage(e.to_string()))?;
            let mtime = meta.modified().ok().and_then(system_time_ms).unwrap_or(0);
            *total_bytes = total_bytes.saturating_add(meta.len());
            if out.len() >= MAX_SNAPSHOT_FILES || *total_bytes > MAX_SNAPSHOT_UNPACK_BYTES {
                return Err(SyncError::InvalidPayload("快照目录超出文件数或体积上限".into()));
            }
            out.push((rel, abs, meta.len(), mtime));
        }
    }
    Ok(())
}

/// 计算目录清单快速签名（相对路径 + 大小 + mtime_ms 的 SHA-256）。
pub fn snapshot_dir_listing_signature(dir: &Path) -> Result<String, SyncError> {
    let entries = collect_dir_entries(dir)?;
    let mut buf = String::new();
    for (idx, (rel, _, size, mtime)) in entries.iter().enumerate() {
        if idx > 0 {
            buf.push('\n');
        }
        use std::fmt::Write as _;
        let _ = write!(&mut buf, "{rel}:{size}:{mtime}");
    }
    Ok(sha256_hex(buf.as_bytes()))
}

/// 将快照目录打成确定性无压缩（STORE）ZIP 字节流。
pub fn pack_snapshot_dir(dir: &Path) -> Result<Vec<u8>, SyncError> {
    let entries = collect_dir_entries(dir)?;
    let fixed_dt = DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0)
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(fixed_dt)
        .unix_permissions(0o644);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (rel, abs, _, _) in entries {
        let safe_rel = validate_zip_rel_path(&rel)?;
        let data = fs::read(&abs).map_err(|e| SyncError::Storage(e.to_string()))?;
        writer.start_file(safe_rel, opts).map_err(|e| SyncError::Storage(e.to_string()))?;
        writer.write_all(&data).map_err(|e| SyncError::Storage(e.to_string()))?;
    }
    let cursor = writer.finish().map_err(|e| SyncError::Storage(e.to_string()))?;
    Ok(cursor.into_inner())
}

/// 安全解压快照 ZIP 并通过 `.part` / `.previous` 原子替换落盘到 `target_dir`。
pub fn unpack_snapshot_zip_atomic(zip_bytes: &[u8], target_dir: &Path) -> Result<(), SyncError> {
    let stamp = system_time_ms(SystemTime::now()).unwrap_or(0);
    let pid = std::process::id();
    let base = target_dir.as_os_str().to_string_lossy();
    let temp_dir = PathBuf::from(format!("{base}.part-{pid}-{stamp}"));
    let prev_dir = PathBuf::from(format!("{base}.previous-{pid}-{stamp}"));
    if let Err(err) = extract_zip_to_dir(zip_bytes, &temp_dir) {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(err);
    }
    swap_dir_atomic(&temp_dir, target_dir, &prev_dir)
}

/// 校验并提取 ZIP 全部文件到临时目录（防路径越界与 256 MiB 体积炸弹）。
fn extract_zip_to_dir(zip_bytes: &[u8], temp_dir: &Path) -> Result<(), SyncError> {
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| SyncError::InvalidPayload(format!("无效快照 ZIP：{e}")))?;
    fs::create_dir_all(temp_dir).map_err(|e| SyncError::Storage(e.to_string()))?;
    let (mut file_count, mut total_written) = (0usize, 0u64);
    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
        if entry.is_dir() { continue; }
        file_count += 1;
        if file_count > MAX_SNAPSHOT_FILES {
            return Err(SyncError::InvalidPayload("快照 ZIP 文件数量超限".into()));
        }
        total_written = extract_zip_entry(&mut entry, temp_dir, total_written)?;
    }
    Ok(())
}

/// 校验单条 ZIP 文件并限流写入临时目录，返回更新后的总字节数。
fn extract_zip_entry(entry: &mut zip::read::ZipFile<'_, Cursor<&[u8]>>, temp_dir: &Path, total_written: u64) -> Result<u64, SyncError> {
    let name = entry.name().map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let rel = validate_zip_rel_path(&name)?;
    let remaining = MAX_SNAPSHOT_UNPACK_BYTES.saturating_sub(total_written);
    if entry.size() > remaining { return Err(SyncError::InvalidPayload("快照 ZIP 解压体积超出 256 MiB 上限".into())); }
    let mut buf = Vec::new();
    entry.by_ref().take(remaining.saturating_add(1)).read_to_end(&mut buf)
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    if (buf.len() as u64) > remaining {
        return Err(SyncError::InvalidPayload("快照 ZIP 实际解压体积超出 256 MiB 上限".into()));
    }
    let dest = temp_dir.join(rel);
    if let Some(parent) = dest.parent() { fs::create_dir_all(parent).map_err(|e| SyncError::Storage(e.to_string()))?; }
    fs::write(&dest, &buf).map_err(|e| SyncError::Storage(e.to_string()))?;
    Ok(total_written.saturating_add(buf.len() as u64))
}

/// Windows 安全目录原子替换：先备份旧目录，安装失败时自动回滚。
fn swap_dir_atomic(temp_dir: &Path, target_dir: &Path, prev_dir: &Path) -> Result<(), SyncError> {
    if let Some(parent) = target_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| SyncError::Storage(e.to_string()))?;
    }
    let had_prev = if target_dir.exists() {
        fs::rename(target_dir, prev_dir).map_err(|e| SyncError::Storage(e.to_string()))?;
        true
    } else {
        false
    };
    if let Err(err) = fs::rename(temp_dir, target_dir) {
        let _ = fs::remove_dir_all(temp_dir);
        if had_prev {
            let _ = fs::rename(prev_dir, target_dir);
        }
        return Err(SyncError::Storage(format!("快照目录原子落盘失败：{err}")));
    }
    if had_prev {
        let _ = fs::remove_dir_all(prev_dir);
    }
    Ok(())
}

/// 校验 ZIP 条目相对路径，拒绝绝对路径、盘符、控制字符与 `..` 越界段。
pub fn validate_zip_rel_path(raw: &str) -> Result<String, SyncError> {
    let norm = raw.trim().replace('\\', "/");
    if norm.is_empty() || norm.starts_with('/') || norm.contains(':') || norm.contains('\0') {
        return Err(SyncError::InvalidPayload(format!("非法 ZIP 条目路径：{raw}")));
    }
    let mut parts = Vec::new();
    for seg in norm.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.chars().any(char::is_control) {
            return Err(SyncError::InvalidPayload(format!("非法 ZIP 路径段：{raw}")));
        }
        parts.push(seg);
    }
    Ok(parts.join("/"))
}

/// 将 `SystemTime` 转为毫秒时间戳。
fn system_time_ms(t: SystemTime) -> Option<u64> {
    t.duration_since(UNIX_EPOCH).ok().and_then(|d| u64::try_from(d.as_millis()).ok())
}

/// 同步目录型网页快照。
pub(crate) fn sync_snapshot_dir<T: crate::webdav::WebDavTransport>(
    transport: &mut T,
    pid: &str,
    att: &mut litboard_protocol::AttachmentSnapshot,
    ctx: &mut crate::assets_sync::AssetSyncContext<'_>,
    report: &mut crate::assets_sync::AssetSyncReport,
) -> Result<(), SyncError> {
    if let Some(name) = crate::sanitize::safe_cloud_name(&att.cloud_name)
        && ctx.skip_verified.is_some_and(|s| s.contains(&name))
    {
        report.verified_names.insert(name); report.verified += 1; report.reused += 1; return Ok(());
    }
    if !att.path.is_empty() && Path::new(&att.path).is_dir() {
        return upload_snapshot_dir(transport, pid, att, ctx, report);
    }
    if let Some(cloud_name) = crate::sanitize::safe_cloud_name(&att.cloud_name) {
        download_snapshot_dir(transport, pid, att, &cloud_name, ctx, report)?;
    } else if !att.cloud_name.is_empty() {
        crate::assets_sync::push_failure(report, pid, att.id.as_str(), true, "快照云端对象名非法");
    }
    Ok(())
}

/// 核验并上传本机快照目录。
fn upload_snapshot_dir<T: crate::webdav::WebDavTransport>(
    transport: &mut T, pid: &str, att: &mut litboard_protocol::AttachmentSnapshot,
    ctx: &mut crate::assets_sync::AssetSyncContext<'_>, report: &mut crate::assets_sync::AssetSyncReport,
) -> Result<(), SyncError> {
    let aid = att.id.as_str().to_owned();
    let Some(cloud_name) = crate::sanitize::safe_cloud_name(&att.cloud_name)
        .or_else(|| crate::sanitize::safe_cloud_name(&format!("{pid}/{aid}.zip")))
    else { crate::assets_sync::push_failure(report, pid, &aid, true, "快照云端对象名非法"); return Ok(()); };
    let list_sig = match snapshot_dir_listing_signature(Path::new(&att.path)) {
        Ok(s) => s, Err(e) => return crate::assets_sync::handle_asset_err(e, report, pid, &aid, true),
    };
    let exp_hash = att.cloud_hash.as_deref().unwrap_or("").to_ascii_lowercase();
    let exp_size = att.cloud_size.flatten().and_then(|v| u64::try_from(v).ok());
    if !exp_hash.is_empty() && att.sync_signature == format!("{list_sig}:{exp_hash}")
        && crate::assets_sync::version_proven(ctx, &cloud_name, &exp_hash, exp_size)
    { report.verified_names.insert(cloud_name); report.verified += 1; report.reused += 1; return Ok(()); }
    let zip = match pack_snapshot_dir(Path::new(&att.path)) {
        Ok(b) => b, Err(e) => return crate::assets_sync::handle_asset_err(e, report, pid, &aid, true),
    };
    let (actual_hash, size) = (sha256_hex(&zip), zip.len() as u64);
    let Some(cloud_name) = crate::assets_sync::ensure_uploaded(transport, ctx, report, &cloud_name,
        &actual_hash, &exp_hash, &zip, "application/octet-stream", pid, &aid, true)? else { return Ok(()); };
    att.cloud_name = cloud_name.clone();
    att.cloud_hash = Some(actual_hash.clone());
    att.cloud_size = Some(Some(size as i64));
    att.sync_signature = format!("{list_sig}:{actual_hash}");
    report.verified_names.insert(cloud_name);
    Ok(())
}

/// 下载并校验快照 ZIP 后原子解压。
fn download_snapshot_dir<T: crate::webdav::WebDavTransport>(
    transport: &mut T, pid: &str, att: &mut litboard_protocol::AttachmentSnapshot, cloud_name: &str,
    ctx: &mut crate::assets_sync::AssetSyncContext<'_>, report: &mut crate::assets_sync::AssetSyncReport,
) -> Result<(), SyncError> {
    let aid = att.id.as_str().to_owned();
    let target_dir = ctx.config_dir.join("synced-attachments/items")
        .join(crate::assets_sync::sanitize_seg(pid)).join(format!("{}.snapshot", crate::assets_sync::sanitize_seg(&aid)));
    let (exp_hash, exp_size) = (att.cloud_hash.as_deref().unwrap_or(""), att.cloud_size.flatten().and_then(|v| u64::try_from(v).ok()));
    if target_dir.is_dir() && !exp_hash.is_empty() && let Ok(zip) = pack_snapshot_dir(&target_dir)
        && sha256_hex(&zip).eq_ignore_ascii_case(exp_hash) && exp_size.is_none_or(|size| size == zip.len() as u64) {
        att.path = target_dir.to_string_lossy().into_owned();
        report.metadata_changed = true;
        return upload_snapshot_dir(transport, pid, att, ctx, report);
    }
    let legacy = crate::assets_sync::legacy_attachment(ctx, pid, &aid, cloud_name);
    let downloaded = match crate::assets_sync::download_and_verify(transport, ctx.opts, cloud_name, exp_hash, exp_size, legacy) {
        Ok(v) => v, Err(e) => return crate::assets_sync::handle_asset_err(e, report, pid, &aid, true),
    };
    install_downloaded_snapshot(ctx, report, pid, att, cloud_name, target_dir, downloaded)
}

/// 安全安装并登记已核验的快照目录。
fn install_downloaded_snapshot(ctx: &mut crate::assets_sync::AssetSyncContext<'_>, report: &mut crate::assets_sync::AssetSyncReport,
    pid: &str, att: &mut litboard_protocol::AttachmentSnapshot, cloud_name: &str, target_dir: PathBuf,
    downloaded: crate::assets_sync::DownloadedObject) -> Result<(), SyncError> {
    let target_dir = if target_dir.exists() { crate::assets_sync::new_cache_path(&target_dir, &downloaded.hash) } else { target_dir };
    if let Err(e) = unpack_snapshot_zip_atomic(&downloaded.bytes, &target_dir) { return crate::assets_sync::handle_asset_err(e, report, pid, att.id.as_str(), true); }
    att.path = target_dir.to_string_lossy().into_owned();
    att.cloud_hash = Some(downloaded.hash.clone());
    att.cloud_size = Some(Some(downloaded.bytes.len() as i64));
    att.sync_signature = snapshot_dir_listing_signature(&target_dir)
        .map_or_else(|_| String::new(), |sig| format!("{sig}:{}", downloaded.hash.to_ascii_lowercase()));
    crate::assets_sync::record_verified(ctx, cloud_name, &downloaded.hash, downloaded.bytes.len() as u64, downloaded.etag.as_deref());
    report.verified_names.insert(cloud_name.to_owned());
    report.downloaded += 1;
    report.metadata_changed = true;
    Ok(())
}
