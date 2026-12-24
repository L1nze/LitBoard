//! 覆盖云端前的本地 `sync-history` 留档与云端 `backups/` 备份链（COPY/GET+PUT 及裁剪）。

use crate::SyncError;
#[path = "backup_local_history.rs"]
mod local_history;
use local_history::archive_local_history;
use crate::webdav::{
    RemoteLibraryState, WebDavMethod, WebDavOptions, WebDavRequest, WebDavTransport,
    check_rate_limit, ensure_remote_dir, join_url,
};
#[path = "backup_rotation.rs"]
mod rotation;
use rotation::prune_remote_backups;
use std::path::Path;

/// 云端备份执行结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupOutcome {
    /// 本机是否已有核验成功的留档。
    pub local_archived: bool,
    /// 云端备份文件名（失败时为 `None`）。
    pub remote_backup_name: Option<String>,
    /// 清理的旧云端备份数量。
    pub pruned_count: usize,
}

/// 先留存本机历史，再尝试云端备份。
pub fn backup_cloud_library<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    baseline: &RemoteLibraryState,
    local_history_dir: &Path,
    backup_stamp: &str,
) -> Result<BackupOutcome, SyncError> {
    archive_local_history(local_history_dir, &baseline.envelope)?;
    let backups_url = join_url(&opts.folder_url, "backups");
    let backup_name = format!("library-{backup_stamp}.json");
    let copied = if rotation::backup_time(&backup_name).is_some()
        && ensure_remote_dir(transport, &backups_url, &opts.headers)?
    {
        let dest_url = join_url(&backups_url, &backup_name);
        copy_or_put_backup(transport, opts, &dest_url, baseline)?
    } else {
        false
    };
    let pruned_count = if copied {
        prune_remote_backups(transport, opts, &backups_url, &backup_name)
    } else {
        0
    };
    Ok(BackupOutcome {
        local_archived: true,
        remote_backup_name: copied.then_some(backup_name),
        pruned_count,
    })
}

/// 无覆盖地复制云端库，支持条件写回退。
fn copy_or_put_backup<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, dest_url: &str, baseline: &RemoteLibraryState,
) -> Result<bool, SyncError> {
    let mut headers = opts.headers.clone();
    headers.insert("Destination".into(), dest_url.to_owned());
    headers.insert("Overwrite".into(), "F".into());
    let copy = transport.execute(WebDavRequest {
        method: WebDavMethod::Copy, url: opts.file_url.clone(), headers, body: Vec::new(),
    })?;
    check_rate_limit(&copy, None, 0)?;
    if matches!(copy.status, 200 | 201 | 204) {
        return Ok(true);
    }
    if matches!(copy.status, 409 | 412) {
        return Ok(false);
    }
    let body = serde_json::to_vec(&baseline.envelope)
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let mut headers = opts.headers.clone();
    headers.insert("Content-Type".into(), "application/json; charset=utf-8".into());
    headers.insert("If-None-Match".into(), "*".into());
    let put = transport.execute(WebDavRequest {
        method: WebDavMethod::Put, url: dest_url.to_owned(), headers, body,
    })?;
    check_rate_limit(&put, None, 0)?;
    Ok(put.is_success())
}
