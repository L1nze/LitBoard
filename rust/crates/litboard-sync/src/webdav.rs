//! WebDAV 逐层 PROPFIND 列举、HEAD 回退与条件写（If-Match/ETag）。

use crate::SyncError;
use crate::envelope::{create_sync_envelope, parse_sync_envelope, workspace_content_hash};
use crate::pacer::{PacingProfile, WebDavPacer};
use crate::propfind_xml;
use litboard_protocol::WorkspaceSnapshot;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub use crate::backup::{BackupOutcome, backup_cloud_library};
pub use crate::webdav_types::{
    RemoteLibraryState, WebDavMethod, WebDavOptions, WebDavRequest, WebDavResponse,
    WebDavTransport,
};
pub use propfind_xml::{PROPFIND_BODY, PropfindListing, parse_propfind_entries};

const PROPFIND_PAGE_SIZE: usize = 750;
const PROPFIND_MAX_DEPTH: usize = 8;
const PROPFIND_MAX_FOLDERS: usize = 2000;

/// 拼接 URL 路径段。
pub fn join_url(base: &str, segment: &str) -> String {
    let left = base.trim_end_matches('/');
    let right = segment.trim_start_matches('/');
    if right.is_empty() { left.to_owned() } else { format!("{left}/{right}") }
}

/// 检查响应是否触发 WebDAV 限流（429 / 503），命中时更新节流器并返回 `RateLimited`。
pub fn check_rate_limit(
    resp: &WebDavResponse,
    pacer: Option<&mut WebDavPacer>,
    now_ms: u64,
) -> Result<(), SyncError> {
    if resp.status != 429 && resp.status != 503 {
        return Ok(());
    }
    let retry_after = resp.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok());
    let reason = if resp.status == 429 { "服务端 429" } else { "服务端 503" };
    let pause = match pacer {
        Some(p) => p.note_rate_limited(now_ms, retry_after, reason),
        None => crate::pacer::RateLimitPause {
            reason: reason.into(),
            resume_at: now_ms.saturating_add(retry_after.unwrap_or(60).saturating_mul(1000)),
        },
    };
    Err(SyncError::RateLimited(pause))
}

/// 读取并校验远端 `litboard-library.json`，版本超界直接报错。
pub fn read_remote_library<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
) -> Result<RemoteLibraryState, SyncError> {
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Get,
        url: opts.file_url.clone(),
        headers: opts.headers.clone(),
        body: Vec::new(),
    })?;
    check_rate_limit(&resp, None, 0)?;
    if resp.status == 404 || resp.status == 409 {
        let empty = create_sync_envelope(&empty_workspace());
        return Ok(RemoteLibraryState {
            exists: false,
            path_conflict: resp.status == 409,
            remote_hash: workspace_content_hash(&empty.to_workspace()),
            envelope: empty,
            etag: resp.header("etag").map(str::to_owned),
        });
    }
    if !resp.is_success() {
        return Err(SyncError::Transport(format!("读取远端库失败（HTTP {}）", resp.status)));
    }
    let envelope = parse_sync_envelope(resp.text()?)?;
    let remote_hash = workspace_content_hash(&envelope.to_workspace());
    Ok(RemoteLibraryState {
        exists: true,
        path_conflict: false,
        envelope,
        etag: resp.header("etag").map(str::to_owned),
        remote_hash,
    })
}

/// 逐层 `Depth: 1` 递归列出云端附件目录，返回 `relative_name -> etag`；不支持 PROPFIND 返回 `Ok(None)`。
pub fn walk_remote_assets<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    verify_listing: bool,
    wanted_folders: Option<&BTreeSet<String>>,
) -> Result<Option<BTreeMap<String, String>>, SyncError> {
    let mut files = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::from([String::new()]);
    while let Some(folder) = queue.pop_front() {
        if !visited.insert(folder.clone()) || visited.len() > PROPFIND_MAX_FOLDERS {
            continue;
        }
        if !folder.is_empty() && folder.split('/').count() > PROPFIND_MAX_DEPTH {
            continue;
        }
        let url = join_url(&opts.attachments_url, &folder);
        let Some(listing) = propfind_folder(transport, opts, &url, verify_listing)? else {
            return Ok(None);
        };
        files.extend(listing.files);
        for sub in listing.folders {
            if !visited.contains(&sub) && wanted_folders.is_none_or(|w| w.contains(&sub)) {
                queue.push_back(sub);
            }
        }
    }
    Ok(Some(files))
}

/// 分页列出单层目录（通用 WebDAV 一次请求，坚果云按 `Range: rows=a-b` 翻页）。
fn propfind_folder<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    folder_url: &str,
    verify_listing: bool,
) -> Result<Option<PropfindListing>, SyncError> {
    let mut combined = PropfindListing::default();
    let mut folder_set = BTreeSet::new();
    for page in 0..40 {
        let mut headers = opts.headers.clone();
        headers.insert("Depth".into(), "1".into());
        headers.insert("Content-Type".into(), "application/xml; charset=utf-8".into());
        if opts.pacing != PacingProfile::Unlimited {
            let start = page * PROPFIND_PAGE_SIZE;
            headers.insert("Range".into(), format!("rows={start}-{}", start + PROPFIND_PAGE_SIZE - 1));
        }
        let resp = transport.execute(WebDavRequest {
            method: WebDavMethod::Propfind,
            url: folder_url.to_owned(),
            headers,
            body: PROPFIND_BODY.as_bytes().to_vec(),
        })?;
        check_rate_limit(&resp, None, 0)?;
        if resp.status == 404 || resp.status == 409 {
            return Ok(if verify_listing && page > 0 { None } else { Some(combined) });
        }
        if matches!(resp.status, 403 | 405 | 501) { return Ok(None); }
        if !resp.is_success() {
            return Err(SyncError::Transport(format!("PROPFIND 失败（HTTP {}）", resp.status)));
        }
        let Some(parsed) = parse_propfind_entries(resp.text()?, &opts.attachments_url, verify_listing) else {
            return Ok(None);
        };
        let fresh = merge_listing_page(&mut combined, &mut folder_set, &parsed);
        if opts.pacing == PacingProfile::Unlimited || parsed.response_count < PROPFIND_PAGE_SIZE {
            return Ok(Some(combined));
        }
        if fresh == 0 {
            return Ok(if verify_listing { None } else { Some(combined) });
        }
    }
    Ok(if verify_listing { None } else { Some(combined) })
}

/// 合并单页 PROPFIND 条目并返回新增数量。
fn merge_listing_page(
    target: &mut PropfindListing,
    folder_set: &mut BTreeSet<String>,
    page: &PropfindListing,
) -> usize {
    let mut fresh = 0;
    for (k, v) in &page.files {
        if !target.files.contains_key(k) {
            target.files.insert(k.clone(), v.clone());
            fresh += 1;
        }
    }
    for folder in &page.folders {
        if folder_set.insert(folder.clone()) {
            target.folders.push(folder.clone());
            fresh += 1;
        }
    }
    fresh
}

/// 少量对象优先 HEAD 核验；遇 403/405/501 自动回退至 PROPFIND 逐层列举。
pub fn probe_or_list_assets<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    candidates: &BTreeSet<String>,
) -> Result<Option<BTreeSet<String>>, SyncError> {
    if candidates.is_empty() { return Ok(Some(BTreeSet::new())); }
    let mut existing = BTreeSet::new();
    for name in candidates {
        let resp = transport.execute(WebDavRequest {
            method: WebDavMethod::Head,
            url: join_url(&opts.attachments_url, name),
            headers: opts.headers.clone(),
            body: Vec::new(),
        })?;
        check_rate_limit(&resp, None, 0)?;
        if matches!(resp.status, 403 | 405 | 501) {
            let listed = walk_remote_assets(transport, opts, false, None)?;
            return Ok(listed.map(|m| m.into_keys().collect()));
        }
        if resp.is_success() {
            existing.insert(name.clone());
        } else if resp.status != 404 {
            return Err(SyncError::Transport(format!("HEAD 核验失败（HTTP {}）", resp.status)));
        }
    }
    Ok(Some(existing))
}

/// 条件写（If-Match / If-None-Match: *）；412 前置条件失败映射为 `RemoteChanged`。
pub fn conditional_put<T: WebDavTransport>(
    transport: &mut T,
    url: &str,
    body: Vec<u8>,
    base_headers: &BTreeMap<String, String>,
    expected_etag: Option<&str>,
    create_only: bool,
) -> Result<WebDavResponse, SyncError> {
    let mut headers = base_headers.clone();
    headers.insert("Content-Type".into(), "application/json; charset=utf-8".into());
    if create_only {
        headers.insert("If-None-Match".into(), "*".into());
    } else if let Some(etag) = expected_etag {
        headers.insert("If-Match".into(), etag.to_owned());
    }
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Put,
        url: url.to_owned(),
        headers,
        body,
    })?;
    check_rate_limit(&resp, None, 0)?;
    if resp.status == 412 {
        return Err(SyncError::RemoteChanged("条件写 ETag 冲突（HTTP 412）".into()));
    }
    if !resp.is_success() {
        return Err(SyncError::Transport(format!("条件写失败（HTTP {}）", resp.status)));
    }
    Ok(resp)
}

/// 确保远端目录存在（MKCOL，405 表示已存在）。
pub(crate) fn ensure_remote_dir<T: WebDavTransport>(
    transport: &mut T,
    url: &str,
    headers: &BTreeMap<String, String>,
) -> Result<bool, SyncError> {
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Mkcol,
        url: url.to_owned(),
        headers: headers.clone(),
        body: Vec::new(),
    })?;
    check_rate_limit(&resp, None, 0)?;
    Ok(resp.is_success() || resp.status == 405)
}

fn empty_workspace() -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        papers: Vec::new(),
        notes: Vec::new(),
        folders: Vec::new(),
        saved_searches: Vec::new(),
        tag_colors: BTreeMap::new(),
        tag_color_records: Vec::new(),
    }
}
