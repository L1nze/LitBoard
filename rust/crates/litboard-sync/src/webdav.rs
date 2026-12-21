//! WebDAV 逐层 PROPFIND 列举、递归 MKCOL、HEAD 回退、503 限流甄别与条件写校验。

use crate::SyncError;
use crate::envelope::{create_sync_envelope, parse_sync_envelope, workspace_content_hash};
use crate::pacer::{PacingProfile, RateLimitPause, WINDOW_MS, WebDavPacer, unix_now_ms};
use crate::propfind_xml;
use litboard_protocol::WorkspaceSnapshot;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub use crate::backup::{BackupOutcome, backup_cloud_library};
pub use crate::pacer::is_jianguoyun_rate_limit_503;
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

/// 甄别 429 与坚果云限流 503，维护期普通 503 返回可区分传输错误。
pub fn check_rate_limit(
    resp: &WebDavResponse,
    pacer: Option<&mut WebDavPacer>,
    now_ms: u64,
) -> Result<(), SyncError> {
    if resp.status != 429 && resp.status != 503 {
        return Ok(());
    }
    if resp.status == 503 && !is_jianguoyun_rate_limit_503(resp) {
        return Err(SyncError::Transport("坚果云服务暂时不可用（HTTP 503）".into()));
    }
    let now = if now_ms == 0 { unix_now_ms() } else { now_ms };
    let retry_after = resp.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok());
    let reason = if resp.status == 429 { "服务端 429" } else { "服务端 503 限流" };
    let pause = match pacer {
        Some(p) => p.note_rate_limited(now, retry_after, reason),
        None => RateLimitPause {
            reason: reason.into(),
            resume_at: now.saturating_add(
                retry_after.map_or(WINDOW_MS, |s| s.saturating_mul(1000).saturating_add(2000)),
            ),
        },
    };
    Err(SyncError::RateLimited(pause))
}

/// 读取并校验远端 `litboard-library.json`，版本超界直接报错。
pub fn read_remote_library<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions) -> Result<RemoteLibraryState, SyncError> {
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Get, url: opts.file_url.clone(), headers: opts.headers.clone(), body: Vec::new(),
    })?;
    check_rate_limit(&resp, None, unix_now_ms())?;
    if resp.status == 404 || resp.status == 409 {
        let empty = create_sync_envelope(&empty_workspace());
        return Ok(RemoteLibraryState {
            exists: false, path_conflict: resp.status == 409,
            remote_hash: workspace_content_hash(&empty.to_workspace()),
            envelope: empty, etag: resp.header("etag").map(str::to_owned),
        });
    }
    if !resp.is_success() { return Err(SyncError::Transport(format!("读取远端库失败（HTTP {}）", resp.status))); }
    let envelope = parse_sync_envelope(resp.text()?)?;
    let remote_hash = workspace_content_hash(&envelope.to_workspace());
    Ok(RemoteLibraryState { exists: true, path_conflict: false, envelope, etag: resp.header("etag").map(str::to_owned), remote_hash })
}

/// 写入后带 `Cache-Control: no-cache` 立即回读远端库并核验内容哈希一致。
pub fn verify_remote_library_write<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    expected_ws: &WorkspaceSnapshot,
) -> Result<RemoteLibraryState, SyncError> {
    let expected_hash = workspace_content_hash(expected_ws);
    let mut verify_opts = opts.clone();
    verify_opts.headers.insert("Cache-Control".into(), "no-cache".into());
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(attempt * 150));
        }
        let actual = read_remote_library(transport, &verify_opts)?;
        if actual.exists && actual.remote_hash == expected_hash {
            return Ok(actual);
        }
    }
    Err(SyncError::Transport("云端写入后校验失败：回读内容与刚写入的文献库不一致".into()))
}

/// 发送 `PROPFIND Depth: 0` 探测目录或根地址连通性与凭据权限。
pub fn probe_base_url<T: WebDavTransport>(
    transport: &mut T,
    url: &str,
    base_headers: &BTreeMap<String, String>,
) -> Result<u16, SyncError> {
    let mut headers = base_headers.clone();
    headers.insert("Depth".into(), "0".into());
    headers.insert("Content-Type".into(), "application/xml; charset=utf-8".into());
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Propfind,
        url: url.to_owned(),
        headers,
        body: PROPFIND_BODY.as_bytes().to_vec(),
    })?;
    check_rate_limit(&resp, None, unix_now_ms())?;
    Ok(resp.status)
}

/// 逐段 `MKCOL` 确保远端相对子目录链存在，命中会话缓存则跳过以节省配额。
pub fn ensure_remote_folder_chain<T: WebDavTransport>(
    transport: &mut T,
    base_url: &str,
    relative_folder: &str,
    headers: &BTreeMap<String, String>,
    created_cache: &mut BTreeSet<String>,
) -> Result<(), SyncError> {
    let trimmed = relative_folder.trim().replace('\\', "/");
    let mut current = base_url.trim_end_matches('/').to_owned();
    for seg in trimmed.split('/').filter(|s| !s.is_empty()) {
        if seg == "." || seg == ".." || seg.chars().any(char::is_control) {
            return Err(SyncError::InvalidPayload(format!("非法远端目录段：{seg}")));
        }
        current = join_url(&current, seg);
        if created_cache.contains(&current) {
            continue;
        }
        if !ensure_remote_dir(transport, &current, headers)? {
            return Err(SyncError::Transport(format!("无法创建远端目录：{current}")));
        }
        created_cache.insert(current.clone());
    }
    Ok(())
}

/// 逐层 `Depth: 1` 递归列出云端附件目录，返回 `relative_name -> etag`。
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

/// 分页列出单层目录（坚果云按 `Range: rows=a-b` 翻页）。
fn propfind_folder<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, folder_url: &str, verify_listing: bool,
) -> Result<Option<PropfindListing>, SyncError> {
    let (mut combined, mut folder_set) = (PropfindListing::default(), BTreeSet::new());
    for page in 0..40 {
        let mut headers = opts.headers.clone();
        headers.insert("Depth".into(), "1".into());
        headers.insert("Content-Type".into(), "application/xml; charset=utf-8".into());
        if opts.pacing != PacingProfile::Unlimited {
            let start = page * PROPFIND_PAGE_SIZE;
            headers.insert("Range".into(), format!("rows={start}-{}", start + PROPFIND_PAGE_SIZE - 1));
        }
        let resp = transport.execute(WebDavRequest {
            method: WebDavMethod::Propfind, url: folder_url.to_owned(), headers, body: PROPFIND_BODY.as_bytes().to_vec(),
        })?;
        check_rate_limit(&resp, None, unix_now_ms())?;
        if resp.status == 404 || resp.status == 409 { return Ok(if verify_listing && page > 0 { None } else { Some(combined) }); }
        if matches!(resp.status, 403 | 405 | 501) { return Ok(None); }
        if !resp.is_success() { return Err(SyncError::Transport(format!("PROPFIND 失败（HTTP {}）", resp.status))); }
        let Some(parsed) = parse_propfind_entries(resp.text()?, &opts.attachments_url, verify_listing) else { return Ok(None); };
        let fresh = merge_listing_page(&mut combined, &mut folder_set, &parsed);
        if opts.pacing == PacingProfile::Unlimited || parsed.response_count < PROPFIND_PAGE_SIZE { return Ok(Some(combined)); }
        if fresh == 0 { return Ok(if verify_listing { None } else { Some(combined) }); }
    }
    Ok(if verify_listing { None } else { Some(combined) })
}

/// 合并单页 PROPFIND 条目并返回新增数量。
fn merge_listing_page(target: &mut PropfindListing, folder_set: &mut BTreeSet<String>, page: &PropfindListing) -> usize {
    let mut fresh = 0;
    for (k, v) in &page.files {
        if target.files.insert(k.clone(), v.clone()).is_none() { fresh += 1; }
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
            method: WebDavMethod::Head, url: join_url(&opts.attachments_url, name),
            headers: opts.headers.clone(), body: Vec::new(),
        })?;
        check_rate_limit(&resp, None, unix_now_ms())?;
        if matches!(resp.status, 403 | 405 | 501) {
            return Ok(walk_remote_assets(transport, opts, false, None)?.map(|m| m.into_keys().collect()));
        }
        if resp.is_success() { existing.insert(name.clone()); }
        else if resp.status != 404 {
            return Err(SyncError::Transport(format!("HEAD 核验失败（HTTP {}）", resp.status)));
        }
    }
    Ok(Some(existing))
}

/// 条件写（If-Match / If-None-Match: *）；412 与条件 409 均映射为 `RemoteChanged`。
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
    let resp = transport.execute(WebDavRequest { method: WebDavMethod::Put, url: url.to_owned(), headers, body })?;
    check_rate_limit(&resp, None, unix_now_ms())?;
    if resp.status == 412 || (resp.status == 409 && (create_only || expected_etag.is_some())) {
        return Err(SyncError::RemoteChanged(format!("条件写前置条件冲突（HTTP {}）", resp.status)));
    }
    if !resp.is_success() {
        return Err(SyncError::Transport(format!("条件写失败（HTTP {}）", resp.status)));
    }
    Ok(resp)
}

/// 确保单层远端目录存在（MKCOL，2xx 或 405 均视为成功）。
pub(crate) fn ensure_remote_dir<T: WebDavTransport>(
    transport: &mut T,
    url: &str,
    headers: &BTreeMap<String, String>,
) -> Result<bool, SyncError> {
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Mkcol, url: url.to_owned(), headers: headers.clone(), body: Vec::new(),
    })?;
    check_rate_limit(&resp, None, unix_now_ms())?;
    Ok(resp.is_success() || resp.status == 405)
}

/// 构造空工作区快照。
fn empty_workspace() -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        papers: Vec::new(), notes: Vec::new(), folders: Vec::new(),
        saved_searches: Vec::new(), tag_colors: BTreeMap::new(), tag_color_records: Vec::new(),
    }
}
