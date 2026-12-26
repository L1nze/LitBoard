//! 附件版本凭证、条件写与内容校验。

use super::*;
use crate::ledger_store::{LedgerObject, remote_key};
use crate::webdav::{AssetHead, head_asset};

/// 已读取并计算摘要的远端对象。
pub(crate) struct DownloadedObject {
    pub(crate) bytes: Vec<u8>,
    pub(crate) hash: String,
    pub(crate) etag: Option<String>,
}

/// 附件对象核验或上传结果。
#[derive(Clone, Copy)]
enum EnsureOutcome {
    Uploaded,
    Reused,
    RemoteVerified,
}

/// 校验并规范化强 HTTP ETag，拒绝弱标签与非法字符。
pub(crate) fn normalize_strong_etag(value: &str) -> Option<&str> {
    if value.bytes().any(|b| b < 0x20 || b == 0x7f) { return None; }
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.starts_with("W/") || trimmed.starts_with("w/") {
        return None;
    }
    let (base, stripped_gzip) = match trimmed.strip_suffix("-gzip") {
        Some(rest) if rest.starts_with('"') && rest.ends_with('"') => (rest, true),
        _ => (trimmed, false),
    };
    let body = if let Some(inner) = base.strip_prefix('"') {
        inner.strip_suffix('"')?
    } else {
        base
    };
    let token = if stripped_gzip { body } else { body.strip_suffix("-gzip").unwrap_or(body) };
    let valid = !token.is_empty()
        && token != "*"
        && token.bytes().all(|b| b == 0x21 || (0x23..=0x7e).contains(&b) || b >= 0x80);
    valid.then_some(token)
}

/// 核对同账号、地址、摘要、长度与规范化强版本凭证。
pub(crate) fn version_proven(ctx: &AssetSyncContext<'_>, name: &str, hash: &str, size: Option<u64>) -> bool {
    let Some(etag) = ctx.known_remote.get(name).and_then(|v| normalize_strong_etag(v)) else { return false; };
    let key = remote_key(ctx.opts);
    if hash.is_empty() || ctx.ledger.remote_key.as_deref() != Some(&key) { return false; }
    if key.starts_with('\n') && ctx.opts.headers.keys().any(|k| k.eq_ignore_ascii_case("Authorization")) { return false; }
    let remote_size = ctx.known_sizes.as_deref().and_then(|s| s.get(name).copied());
    ctx.ledger.folders.get(ctx.opts.folder_url.trim().trim_end_matches('/')).and_then(|b| b.objects.get(name))
        .is_some_and(|obj| obj.hash.eq_ignore_ascii_case(hash)
            && size.is_none_or(|s| s == obj.size)
            && remote_size.is_none_or(|s| s == obj.size)
            && obj.etag.as_deref().and_then(normalize_strong_etag) == Some(etag)
            && obj.object_url.as_deref() == Some(&join_url(&ctx.opts.attachments_url, name)))
}

/// 保存实际核实内容及响应版本，每累积 3 项同步节流后落盘。
pub(crate) fn record_verified(ctx: &mut AssetSyncContext<'_>, name: &str, hash: &str, size: u64, etag: Option<&str>) {
    let etag = etag.and_then(normalize_strong_etag).map(str::to_owned);
    ctx.known_remote.insert(name.to_owned(), etag.clone().unwrap_or_default());
    if let Some(sizes) = ctx.known_sizes.as_deref_mut() { sizes.insert(name.to_owned(), size); }
    if ctx.ledger.remote_key.as_deref() != Some(&remote_key(ctx.opts)) { return; }
    let bucket = ctx.ledger.folders.entry(ctx.opts.folder_url.trim().trim_end_matches('/').to_owned()).or_default();
    let local_sig = bucket.objects.get(name)
        .filter(|prev| prev.size == size && prev.hash.eq_ignore_ascii_case(hash))
        .and_then(|prev| prev.local_sig.clone());
    bucket.objects.insert(name.to_owned(), LedgerObject { hash: hash.to_ascii_lowercase(), size,
        updated_at: ctx.now_ms, etag, object_url: Some(join_url(&ctx.opts.attachments_url, name)), local_sig });
    ctx.ledger_dirty += 1;
    if ctx.ledger_dirty >= 3 {
        ctx.ledger_dirty = 0;
        if let Some(handle) = &ctx.pacer_state && let Ok(mut state) = handle.lock().map(|g| g.clone()) {
            let disk = crate::ledger_store::load_remote_ledger(ctx.config_dir, ctx.opts);
            let disk_resume = crate::ledger_store::get_folder_pacer_state(&disk, &ctx.opts.folder_url).resume_at;
            state.resume_at = state.resume_at.max(disk_resume);
            crate::ledger_store::set_folder_pacer_state(ctx.ledger, &ctx.opts.folder_url, state);
        }
        let _ = crate::ledger_store::save_asset_ledger(ctx.config_dir, ctx.ledger);
    }
}

/// 更新同源台账对象的本机文件快速签名。
pub(crate) fn record_local_sig(ctx: &mut AssetSyncContext<'_>, name: &str, sig: &str) {
    if ctx.ledger.remote_key.as_deref() != Some(&remote_key(ctx.opts)) { return; }
    let folder = ctx.opts.folder_url.trim().trim_end_matches('/');
    if let Some(obj) = ctx.ledger.folders.get_mut(folder).and_then(|b| b.objects.get_mut(name)) {
        obj.local_sig = Some(sig.to_owned());
    }
}

/// 检查同源台账中是否已记录匹配的本机文件签名。
pub(crate) fn ledger_local_sig_matches(ctx: &AssetSyncContext<'_>, name: &str, sig: &str) -> bool {
    if ctx.ledger.remote_key.as_deref() != Some(&remote_key(ctx.opts)) { return false; }
    let folder = ctx.opts.folder_url.trim().trim_end_matches('/');
    ctx.ledger.folders.get(folder).and_then(|b| b.objects.get(name))
        .is_some_and(|obj| obj.local_sig.as_deref() == Some(sig))
}

/// 上传或核验对象，冲突时分配独立名称。
#[allow(clippy::too_many_arguments)]
pub(crate) fn ensure_uploaded<T: WebDavTransport>(
    transport: &mut T, ctx: &mut AssetSyncContext<'_>, report: &mut AssetSyncReport,
    name: &str, hash: &str, exp_hash: &str, body: &[u8], content_type: &str,
    pid: &str, aid: &str, is_snapshot: bool,
) -> Result<Option<String>, SyncError> {
    let original = name;
    match choose_object(transport, ctx, name, hash, exp_hash, body, content_type) {
        Ok((name, outcome)) => {
            match outcome {
                EnsureOutcome::Uploaded => report.uploaded += 1,
                EnsureOutcome::Reused => { report.verified += 1; report.reused += 1; }
                EnsureOutcome::RemoteVerified => report.verified += 1,
            }
            let uploaded = matches!(outcome, EnsureOutcome::Uploaded);
            report.metadata_changed |= uploaded || name != original || !exp_hash.eq_ignore_ascii_case(hash);
            Ok(Some(name))
        }
        Err(err) => { handle_asset_err(err, report, pid, aid, is_snapshot)?; Ok(None) }
    }
}

/// 保留旧版本并复用通过核验的候选。
fn choose_object<T: WebDavTransport>(transport: &mut T, ctx: &mut AssetSyncContext<'_>, name: &str,
    hash: &str, exp_hash: &str, body: &[u8], content_type: &str) -> Result<(String, EnsureOutcome), SyncError> {
    if (exp_hash.is_empty() || exp_hash.eq_ignore_ascii_case(hash))
        && let Some(outcome) = verify_or_create(transport, ctx, name, hash, body, content_type)? {
        return Ok((name.to_owned(), outcome));
    }
    for index in 0..32 {
        let candidate = asset_paths::version_object_name(name, hash, index);
        if let Some(outcome) = verify_or_create(transport, ctx, &candidate, hash, body, content_type)? {
            return Ok((candidate, outcome));
        }
    }
    Err(SyncError::Transport("附件版本名称冲突过多".into()))
}

/// 比对已有内容或条件创建新对象。
fn verify_or_create<T: WebDavTransport>(transport: &mut T, ctx: &mut AssetSyncContext<'_>, name: &str,
    hash: &str, body: &[u8], content_type: &str) -> Result<Option<EnsureOutcome>, SyncError> {
    let size = body.len() as u64;
    if version_proven(ctx, name, hash, Some(size)) { return Ok(Some(EnsureOutcome::Reused)); }
    if ctx.known_remote.contains_key(name) { return verify_existing(transport, ctx, name, hash, size); }
    let head = head_asset(transport, ctx.opts, name)?;
    if let AssetHead::Present(etag, head_size) = &head {
        ctx.known_remote.insert(name.to_owned(), etag.clone());
        if let (Some(len), Some(sizes)) = (*head_size, ctx.known_sizes.as_deref_mut()) {
            sizes.insert(name.to_owned(), len);
        }
        if version_proven(ctx, name, hash, Some(size)) { return Ok(Some(EnsureOutcome::Reused)); }
    }
    if !matches!(head, AssetHead::Missing) {
        if let Some(remote) = fetch_remote_object(transport, ctx.opts, name)? {
            return Ok(verify_downloaded(ctx, name, hash, size, &remote));
        }
        ctx.known_remote.remove(name);
    }
    let parent = name.rsplit_once('/').map_or("", |(p, _)| p);
    let relative = if parent.is_empty() { "attachments".into() } else { format!("attachments/{parent}") };
    ensure_remote_folder_chain(transport, &ctx.opts.folder_url, &relative, &ctx.opts.headers, ctx.created_dirs)?;
    put_raw_object(transport, ctx, name, body, content_type, hash)
}

/// 读取旧对象内容，异内容保留原物。
fn verify_existing<T: WebDavTransport>(transport: &mut T, ctx: &mut AssetSyncContext<'_>, name: &str,
    hash: &str, size: u64) -> Result<Option<EnsureOutcome>, SyncError> {
    let remote = read_remote_object(transport, ctx.opts, name)?;
    Ok(verify_downloaded(ctx, name, hash, size, &remote))
}

/// 记录实读版本并比较内容。
fn verify_downloaded(ctx: &mut AssetSyncContext<'_>, name: &str, hash: &str, size: u64,
    remote: &DownloadedObject) -> Option<EnsureOutcome> {
    let actual_size = remote.bytes.len() as u64;
    record_verified(ctx, name, &remote.hash, actual_size, remote.etag.as_deref());
    (actual_size == size && remote.hash.eq_ignore_ascii_case(hash)).then_some(EnsureOutcome::RemoteVerified)
}

/// 条件上传并收集可信版本响应。
fn put_raw_object<T: WebDavTransport>(transport: &mut T, ctx: &mut AssetSyncContext<'_>, name: &str,
    body: &[u8], content_type: &str, hash: &str) -> Result<Option<EnsureOutcome>, SyncError> {
    let mut headers = ctx.opts.headers.clone();
    headers.insert("Content-Type".into(), content_type.to_owned());
    headers.insert("If-None-Match".into(), "*".into());
    let resp = transport.execute(WebDavRequest { method: WebDavMethod::Put, url: join_url(&ctx.opts.attachments_url, name), headers, body: body.to_vec() })?;
    check_rate_limit(&resp, None, ctx.now_ms)?;
    let size = body.len() as u64;
    if resp.status == 412 { return verify_existing(transport, ctx, name, hash, size); }
    if !resp.is_success() { return Err(SyncError::Transport(format!("附件上传失败（HTTP {}）", resp.status))); }
    if matches!(resp.status, 200 | 201 | 204) && let Some(etag) = resp.header("etag").and_then(normalize_strong_etag) {
        record_verified(ctx, name, hash, size, Some(etag));
    } else if verify_existing(transport, ctx, name, hash, size)?.is_none() {
        return Err(SyncError::InvalidPayload("附件上传后内容核验失败".into()));
    }
    Ok(Some(EnsureOutcome::Uploaded))
}

/// 无缓存读取完整远端对象及响应版本。
fn read_remote_object<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, name: &str) -> Result<DownloadedObject, SyncError> {
    fetch_remote_object(transport, opts, name)?
        .ok_or_else(|| SyncError::Transport("附件下载失败（HTTP 404）".into()))
}

/// 读取真实字节，只有明确的 404 表示缺失。
fn fetch_remote_object<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, name: &str) -> Result<Option<DownloadedObject>, SyncError> {
    let mut headers = opts.headers.clone();
    headers.insert("Cache-Control".into(), "no-cache".into());
    let resp = transport.execute(WebDavRequest { method: WebDavMethod::Get, url: join_url(&opts.attachments_url, name), headers, body: Vec::new() })?;
    check_rate_limit(&resp, None, 0)?;
    if resp.status == 404 { return Ok(None); }
    if resp.status != 200 { return Err(SyncError::Transport(format!("附件下载失败（HTTP {}）", resp.status))); }
    let hash = sha256_hex(&resp.body);
    let etag = resp.header("etag").and_then(normalize_strong_etag).map(str::to_owned);
    Ok(Some(DownloadedObject { bytes: resp.body, hash, etag }))
}

/// 下载并校验摘要与字节长度。
pub(crate) fn download_and_verify<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions,
    name: &str, exp_hash: &str, exp_size: Option<u64>, legacy_source: bool) -> Result<DownloadedObject, SyncError> {
    if exp_hash.is_empty() && !legacy_source {
        return Err(SyncError::InvalidPayload("缺少本地源件及可信附件摘要".into()));
    }
    let remote = read_remote_object(transport, opts, name)?;
    if !exp_hash.is_empty() && !remote.hash.eq_ignore_ascii_case(exp_hash) {
        return Err(SyncError::InvalidPayload("附件 SHA-256 校验不匹配".into()));
    }
    if exp_size.is_some_and(|s| s != remote.bytes.len() as u64) {
        return Err(SyncError::InvalidPayload("附件字节长度校验不匹配".into()));
    }
    Ok(remote)
}

#[cfg(test)]
mod tests {
    use super::normalize_strong_etag;
    use crate::mirror::is_strong_etag;

    /// 校验强 ETag 规范化对无引号、混合引号及代理后缀的兼容。
    #[test]
    fn strong_etag_accepts_unquoted_quoted_and_gzip() {
        for raw in [
            "UsZ7ybf73r39UXEEPQs5qA",
            "\"UsZ7ybf73r39UXEEPQs5qA\"",
            "\"UsZ7ybf73r39UXEEPQs5qA-gzip\"",
            "\"UsZ7ybf73r39UXEEPQs5qA\"-gzip",
            "UsZ7ybf73r39UXEEPQs5qA-gzip",
        ] {
            assert_eq!(normalize_strong_etag(raw), Some("UsZ7ybf73r39UXEEPQs5qA"), "raw={raw}");
            assert!(is_strong_etag(Some(raw)), "raw={raw}");
        }
    }

    /// 拒绝弱标签、空值、通配符、未闭合引号及空白控制字符。
    #[test]
    fn strong_etag_rejects_weak_empty_and_malformed() {
        for raw in [
            "", "   ", "\"\"", "\"\"-gzip", "-gzip", "\"-gzip\"",
            "W/\"abc\"", "w/\"abc\"", "W/abc", "w/abc", "W/\"abc\"-gzip",
            "\"unmatched", "unmatched\"", "\"\"double\"\"", "a b", "\"a b\"",
            "\"a\"b\"", "abc\r\n", "abc\tdef", "*", "\"*\"",
        ] {
            assert_eq!(normalize_strong_etag(raw), None, "raw={raw}");
            assert!(!is_strong_etag(Some(raw)), "raw={raw}");
        }
        assert!(!is_strong_etag(None));
    }
}
