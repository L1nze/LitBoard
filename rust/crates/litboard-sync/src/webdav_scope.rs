//! 普通同步的父目录合并查询及对象级版本回退。

use super::*;

/// 对象级 HEAD 已观察到的状态。
pub(crate) enum AssetHead {
    Present(String, Option<u64>),
    Missing,
    Unavailable,
}

/// 无缓存探测单个对象，明确区分缺失和未知。
pub(crate) fn head_asset<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, name: &str)
    -> Result<AssetHead, SyncError> {
    let mut headers = opts.headers.clone();
    headers.insert("Cache-Control".into(), "no-cache".into());
    let resp = transport.execute(WebDavRequest { method: WebDavMethod::Head,
        url: join_url(&opts.attachments_url, name), headers, body: Vec::new() })?;
    check_rate_limit(&resp, None, unix_now_ms())?;
    match resp.status {
        404 => Ok(AssetHead::Missing),
        403 | 405 | 409 | 501 => Ok(AssetHead::Unavailable),
        200..=299 => Ok(AssetHead::Present(
            resp.header("etag").unwrap_or_default().to_owned(),
            resp.header("content-length").and_then(|v| v.trim().parse().ok()),
        )),
        _ => Err(SyncError::Transport(format!("HEAD 核验失败（HTTP {}）", resp.status))),
    }
}

#[derive(Default)]
struct ParentQuery<'a> {
    names: Vec<&'a str>,
    pending: usize,
}

#[derive(Default)]
pub(crate) struct ScopedVersions {
    pub(crate) files: BTreeMap<String, String>,
    pub(crate) sizes: BTreeMap<String, u64>,
    unresolved: bool,
}

/// 核验候选对象存在性，未知项返回不可判定。
pub fn probe_or_list_assets<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions,
    candidates: &BTreeSet<String>) -> Result<Option<BTreeSet<String>>, SyncError> {
    let result = query_scoped(transport, opts, candidates, &BTreeMap::new(), None)?;
    Ok((!result.unresolved).then(|| result.files.into_keys().filter(|name| candidates.contains(name)).collect()))
}

/// 只返回实际观察到的对象版本与字节长度，遗漏仍需核验。
pub(crate) fn scoped_asset_versions<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, candidates: &BTreeSet<String>,
    pending: &BTreeMap<String, usize>, on_progress: Option<&dyn Fn(usize, usize)>,
) -> Result<ScopedVersions, SyncError> {
    query_scoped(transport, opts, candidates, pending, on_progress)
}

/// 按直接父目录合并登记名及待补对象。
fn query_scoped<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, candidates: &BTreeSet<String>,
    pending: &BTreeMap<String, usize>, on_progress: Option<&dyn Fn(usize, usize)>,
) -> Result<ScopedVersions, SyncError> {
    let mut groups = BTreeMap::<&str, ParentQuery<'_>>::new();
    for name in candidates {
        let parent = name.rsplit_once('/').map_or("", |(p, _)| p);
        groups.entry(parent).or_default().names.push(name);
    }
    for (parent, count) in pending {
        groups.entry(parent).or_default().pending = *count;
    }
    let mut fresh = opts.clone();
    fresh.headers.insert("Cache-Control".into(), "no-cache".into());
    let total = groups.len();
    let mut result = ScopedVersions::default();
    for (idx, (parent, group)) in groups.into_iter().enumerate() {
        if let Some(cb) = on_progress { cb(idx + 1, total); }
        query_parent(transport, &fresh, parent, &group, &mut result)?;
    }
    Ok(result)
}

/// 单对象探测，多对象按父目录分页列举。
fn query_parent<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, parent: &str,
    group: &ParentQuery<'_>, result: &mut ScopedVersions) -> Result<(), SyncError> {
    let url = join_url(&opts.attachments_url, parent);
    if group.names.len() + group.pending <= 1 {
        if let Some(name) = group.names.first() {
            query_single(transport, opts, &url, name, result)?;
        }
        return Ok(());
    }
    if let Some(listing) = propfind_folder(transport, opts, &url, true)? {
        result.files.extend(listing.files);
        result.sizes.extend(listing.sizes);
    }
    for &name in &group.names {
        if !result.files.contains_key(name) {
            match head_asset(transport, opts, name)? {
                AssetHead::Present(etag, size) => {
                    if let Some(len) = size { result.sizes.insert(name.to_owned(), len); }
                    result.files.insert(name.to_owned(), etag);
                }
                AssetHead::Missing => {}
                AssetHead::Unavailable => result.unresolved = true,
            }
        }
    }
    Ok(())
}

/// HEAD 不可用或缺版本时仅回退当前父目录。
fn query_single<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, url: &str,
    name: &str, result: &mut ScopedVersions) -> Result<(), SyncError> {
    let head = head_asset(transport, opts, name)?;
    let fallback = match head {
        AssetHead::Present(etag, size) => {
            let no_version = etag.is_empty() && opts.pacing != PacingProfile::Unlimited;
            if let Some(len) = size { result.sizes.insert(name.to_owned(), len); }
            result.files.insert(name.to_owned(), etag);
            no_version
        }
        AssetHead::Missing => false,
        AssetHead::Unavailable => true,
    };
    if fallback {
        if let Some(listing) = propfind_folder(transport, opts, url, true)? {
            result.files.extend(listing.files);
            result.sizes.extend(listing.sizes);
        }
        result.unresolved |= !result.files.contains_key(name);
    }
    Ok(())
}
