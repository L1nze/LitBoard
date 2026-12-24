//! 便携配置 WebDAV 传输，保护首次上传及跨设备并发修改。
use super::{PortableConfigPayload, SyncError, decrypt_portable_config, encrypt_portable_config, merge_portable_configs};
use std::collections::BTreeSet;
use crate::webdav::{
    WebDavMethod, WebDavOptions, WebDavRequest, WebDavTransport, check_rate_limit,
    WebDavResponse, conditional_put, ensure_remote_folder_chain, join_url,
};

/// 经 WebDAV 读取、非破坏合并并在需要时加密回写 `config/litboard-config.enc`。
pub fn sync_portable_config<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    password: &str,
    local: &PortableConfigPayload,
    created_dirs: &mut BTreeSet<String>,
) -> Result<Option<PortableConfigPayload>, SyncError> {
    if password.is_empty() {
        return Ok(None);
    }
    validate_provider_ids(local)?;
    let config_url = join_url(&opts.folder_url, "config/litboard-config.enc");
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Get, url: config_url.clone(), headers: opts.headers.clone(), body: Vec::new(),
    })?;
    check_rate_limit(&resp, None, 0)?;
    if resp.status == 404 || resp.status == 409 {
        let mut initial = local.clone();
        if initial.updated_at <= 0 { initial.updated_at = crate::pacer::unix_now_ms() as i64; }
        upload_encrypted_config(transport, opts, &config_url, &initial, password, created_dirs, None)?;
        initial.source_revision = Some(local.updated_at);
        initial.prefer_remote_on_first_pull = false;
        return Ok(Some(initial));
    }
    sync_existing_config(transport, opts, password, local, created_dirs, &config_url, &resp)
}

/// 合并已有云端配置并按版本提交。
fn sync_existing_config<T: WebDavTransport>(transport: &mut T, opts: &WebDavOptions, password: &str, local: &PortableConfigPayload, created_dirs: &mut BTreeSet<String>, config_url: &str, resp: &WebDavResponse) -> Result<Option<PortableConfigPayload>, SyncError> {
    if !resp.is_success() {
        return Err(SyncError::Transport(format!("读取云端加密配置失败（HTTP {}）", resp.status)));
    }
    let remote = decrypt_portable_config(resp.text()?, password)?;
    validate_provider_ids(&remote)?;
    let mut outcome = merge_portable_configs(local, &remote);
    if outcome.should_upload_remote {
        if outcome.merged.updated_at == i64::MAX && local.updated_at.max(remote.updated_at) == i64::MAX {
            return Err(SyncError::RemoteChanged("便携配置版本已达上限".into()));
        }
        upload_encrypted_config(transport, opts, config_url, &outcome.merged, password, created_dirs, Some(resp))?;
    }
    outcome.merged.source_revision = Some(local.updated_at);
    Ok(outcome.local_changed.then_some(outcome.merged))
}

/// 拒绝可能共用凭据槽的重复服务商。
fn validate_provider_ids(payload: &PortableConfigPayload) -> Result<(), SyncError> {
    let mut seen = BTreeSet::new();
    if payload.agent_providers.iter().any(|p| p.id.is_empty() || p.id.trim() != p.id || !seen.insert(&p.id)) {
        return Err(SyncError::InvalidPayload("便携配置含无效或重复的服务商标识".into()));
    }
    Ok(())
}

/// 确保 `config/` 目录存在并加密上传 `litboard-config.enc`。
fn upload_encrypted_config<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    config_url: &str,
    payload: &PortableConfigPayload,
    password: &str,
    created_dirs: &mut BTreeSet<String>,
    previous: Option<&WebDavResponse>,
) -> Result<(), SyncError> {
    ensure_remote_folder_chain(transport, &opts.folder_url, "config", &opts.headers, created_dirs)?;
    let encrypted = encrypt_portable_config(payload, password, 1)?;
    let etag = previous.and_then(|r| r.header("etag")).filter(|v| crate::mirror::is_strong_etag(Some(v)));
    if let Some(baseline) = previous && etag.is_none() {
        verify_config(transport, opts, config_url, baseline)?;
    }
    conditional_put(transport, config_url, encrypted.into_bytes(), &opts.headers, etag, previous.is_none())?;
    Ok(())
}

/// 无强版本号的服务器写前核对原始内容。
fn verify_config<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, url: &str, baseline: &WebDavResponse,
) -> Result<(), SyncError> {
    let mut headers = opts.headers.clone();
    headers.insert("Cache-Control".into(), "no-cache".into());
    let current = transport.execute(WebDavRequest {
        method: WebDavMethod::Get, url: url.into(), headers, body: Vec::new(),
    })?;
    check_rate_limit(&current, None, crate::pacer::unix_now_ms())?;
    if current.status != 200 || current.body != baseline.body {
        return Err(SyncError::RemoteChanged("云端配置已变化，请重新同步".into()));
    }
    Ok(())
}
