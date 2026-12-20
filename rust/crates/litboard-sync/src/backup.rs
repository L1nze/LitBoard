//! 覆盖云端前的本地 `sync-history` 留档与云端 `backups/` 备份链（COPY/GET+PUT 及裁剪）。

use crate::SyncError;
use crate::envelope::{SyncEnvelope, fnv1a_128_hex};
use crate::propfind_xml::{PROPFIND_BODY, parse_propfind_entries};
use crate::webdav::{
    RemoteLibraryState, WebDavMethod, WebDavOptions, WebDavRequest, WebDavTransport,
    check_rate_limit, ensure_remote_dir, join_url,
};
use std::fs;
use std::path::Path;

const LOCAL_HISTORY_KEEP: usize = 20;
const REMOTE_BACKUP_KEEP: usize = 5;
const REMOTE_BACKUP_PRUNE_AT: usize = 8;

/// 云端备份执行结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupOutcome {
    /// 本机留档是否已成功写入。
    pub local_archived: bool,
    /// 云端备份文件名（失败时为 `None`）。
    pub remote_backup_name: Option<String>,
    /// 清理的旧云端备份数量。
    pub pruned_count: usize,
}

/// 覆盖云端前先写本地 `sync-history`（必须成功），再尽力执行云端 COPY（失败回退 PUT）并裁剪旧备份。
pub fn backup_cloud_library<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    baseline: &RemoteLibraryState,
    local_history_dir: &Path,
    backup_stamp: &str,
) -> Result<BackupOutcome, SyncError> {
    archive_local_history(local_history_dir, &baseline.envelope)?;
    let backups_url = join_url(&opts.folder_url, "backups");
    let _ = ensure_remote_dir(transport, &backups_url, &opts.headers)?;
    let backup_name = format!("library-{backup_stamp}.json");
    let dest_url = join_url(&backups_url, &backup_name);
    let copied = copy_or_put_backup(transport, opts, &dest_url, baseline)?;
    let pruned_count = if copied {
        prune_remote_backups(transport, opts, &backups_url).unwrap_or(0)
    } else {
        0
    };
    Ok(BackupOutcome {
        local_archived: true,
        remote_backup_name: copied.then_some(backup_name),
        pruned_count,
    })
}

/// 本地 `sync-history/` 内容寻址留档并按策略保留最新 20 份。
fn archive_local_history(dir: &Path, envelope: &SyncEnvelope) -> Result<(), SyncError> {
    fs::create_dir_all(dir).map_err(|e| SyncError::Storage(e.to_string()))?;
    let bytes = serde_json::to_vec_pretty(envelope)
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let digest = &fnv1a_128_hex(&bytes)[..16];
    let target = dir.join(format!("library-{digest}.json"));
    if !target.exists() {
        fs::write(&target, &bytes).map_err(|e| SyncError::Storage(e.to_string()))?;
    }
    prune_local_history(dir);
    Ok(())
}

/// 本地 `sync-history/` 超过 20 份时按修改时间裁剪旧档。
fn prune_local_history(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with("library-") && name_str.ends_with(".json") {
                let mtime = e.metadata().ok().and_then(|m| m.modified().ok()).unwrap_or(std::time::UNIX_EPOCH);
                Some((mtime, e.path()))
            } else {
                None
            }
        })
        .collect();
    if files.len() <= LOCAL_HISTORY_KEEP {
        return;
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, stale) in files.into_iter().skip(LOCAL_HISTORY_KEEP) {
        let _ = fs::remove_file(stale);
    }
}

/// 尝试 WebDAV COPY；若服务端不支持 COPY 则回退 PUT 写入当前基线内容。
fn copy_or_put_backup<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    dest_url: &str,
    baseline: &RemoteLibraryState,
) -> Result<bool, SyncError> {
    let mut headers = opts.headers.clone();
    headers.insert("Destination".into(), dest_url.to_owned());
    headers.insert("Overwrite".into(), "T".into());
    let copy_resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Copy,
        url: opts.file_url.clone(),
        headers,
        body: Vec::new(),
    })?;
    check_rate_limit(&copy_resp, None, 0)?;
    if copy_resp.is_success() {
        return Ok(true);
    }
    let body = serde_json::to_vec(&baseline.envelope)
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let mut put_headers = opts.headers.clone();
    put_headers.insert("Content-Type".into(), "application/json; charset=utf-8".into());
    let put_resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Put,
        url: dest_url.to_owned(),
        headers: put_headers,
        body,
    })?;
    check_rate_limit(&put_resp, None, 0)?;
    Ok(put_resp.is_success())
}

/// 远端 `backups/` 超过 8 份时裁剪至最新 5 份。
fn prune_remote_backups<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    backups_url: &str,
) -> Result<usize, SyncError> {
    let mut headers = opts.headers.clone();
    headers.insert("Depth".into(), "1".into());
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Propfind,
        url: backups_url.to_owned(),
        headers,
        body: PROPFIND_BODY.as_bytes().to_vec(),
    })?;
    if !resp.is_success() {
        return Ok(0);
    }
    let Some(listing) = parse_propfind_entries(resp.text()?, backups_url, false) else {
        return Ok(0);
    };
    let mut names: Vec<String> = listing
        .files
        .into_keys()
        .filter(|n| n.starts_with("library-") && n.ends_with(".json"))
        .collect();
    if names.len() <= REMOTE_BACKUP_PRUNE_AT {
        return Ok(0);
    }
    names.sort();
    names.reverse();
    let mut deleted = 0;
    for old_name in names.into_iter().skip(REMOTE_BACKUP_KEEP) {
        let del = transport.execute(WebDavRequest {
            method: WebDavMethod::Delete,
            url: join_url(backups_url, &old_name),
            headers: opts.headers.clone(),
            body: Vec::new(),
        })?;
        check_rate_limit(&del, None, 0)?;
        if !del.is_success() && del.status != 404 {
            break;
        }
        deleted += 1;
    }
    Ok(deleted)
}
