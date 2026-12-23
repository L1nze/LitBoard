//! 跨设备加密便携配置 `config/litboard-config.enc`（兼容 Electron scrypt + AES-256-GCM）。

use crate::SyncError;
use crate::webdav::{
    WebDavMethod, WebDavOptions, WebDavRequest, WebDavTransport, check_rate_limit,
    ensure_remote_folder_chain, join_url,
};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use scrypt::{Params as ScryptParams, scrypt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const SCRYPT_LOG_N: u8 = 14;
const SCRYPT_R: u32 = 8;
const SCRYPT_P: u32 = 1;
const KEY_LEN: usize = 32;
const TAG_LEN: usize = 16;

/// 便携加密信封外层结构（与 `portable-settings.js` 完全一致）。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncryptedConfigEnvelope {
    version: u16,
    #[serde(default = "default_kdf")]
    kdf: String,
    salt: String,
    iv: String,
    tag: String,
    data: String,
}

/// 跨设备同步的单个 AI 服务商便携条目。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PortableAgentProvider {
    /// 服务商 ID。
    pub id: String,
    /// 显示名称。
    pub name: String,
    /// 协议类型。
    pub protocol: String,
    /// 接口基址。
    pub base_url: String,
    /// 可选模型列表。
    pub models: Vec<String>,
    /// 解密后的 API Key（同步文件整体 AES-GCM 加密）。
    pub api_key: String,
    /// 保留未知字段以兼容 Electron 扩展属性。
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// 跨设备加密同步的便携设置载荷。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PortableConfigPayload {
    /// 载荷版本号（默认 2）。
    #[serde(default = "default_payload_version")]
    pub version: u16,
    /// 最近修改时间戳（毫秒）。
    pub updated_at: i64,
    /// 划词翻译服务商。
    pub translator_provider: String,
    /// 划词翻译模型。
    pub translator_model: String,
    /// 划词翻译目标语言。
    pub translator_target: String,
    /// 划词翻译 API Key。
    pub translator_api_key: String,
    /// SciGreat 分区 API Key。
    pub scigreat_api_key: String,
    /// EasyScholar 分区 API Key。
    pub easyscholar_api_key: String,
    /// AI 服务商列表。
    pub agent_providers: Vec<PortableAgentProvider>,
    /// 当前激活 AI 服务商 ID。
    pub agent_active_provider_id: String,
    /// 向量嵌入服务商。
    pub embed_provider: String,
    /// 向量嵌入基址。
    pub embed_base_url: String,
    /// 向量嵌入模型。
    pub embed_model: String,
    /// 向量嵌入 API Key。
    pub embed_api_key: String,
    /// OpenAlex 联系邮箱。
    pub openalex_email: String,
    /// OpenAlex API Key。
    pub openalex_api_key: String,
    /// Elsevier API Key。
    pub elsevier_api_key: String,
    /// TinyFish API Key。
    pub tinyfish_api_key: String,
    /// Semantic Scholar API Key。
    pub semanticscholar_api_key: String,
    /// 期刊分区服务商。
    pub rank_provider: String,
    /// Zotero 云附件目录名。
    pub zotero_web_dav_folder: String,
    /// PDF 重命名模板。
    pub rename_template: String,
    /// 保留 Electron 其余便携字段。
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// 便携设置非破坏合并结果。
#[derive(Debug, Clone, PartialEq)]
pub struct PortableConfigMerge {
    /// 合并后的便携配置。
    pub merged: PortableConfigPayload,
    /// 是否需要将合并结果写回云端。
    pub should_upload_remote: bool,
    /// 本机配置相对合并前是否发生变化。
    pub local_changed: bool,
}

/// 使用 `scrypt(N=16384,r=8,p=1)` 与 `AES-256-GCM` 加密便携配置为 JSON 信封。
pub fn encrypt_portable_config(payload: &PortableConfigPayload, password: &str, envelope_version: u16) -> Result<String, SyncError> {
    let (mut salt, mut iv) = ([0u8; 16], [0u8; 12]);
    getrandom::fill(&mut salt).and_then(|()| getrandom::fill(&mut iv))
        .map_err(|e| SyncError::Storage(format!("无法获取系统随机数：{e}")))?;
    let key = derive_scrypt_key(password, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| SyncError::InvalidPayload(format!("初始化 AES-GCM 失败：{e}")))?;
    let plain = serde_json::to_vec(payload).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let mut sealed = cipher.encrypt(&Nonce::from(iv), plain.as_ref())
        .map_err(|e| SyncError::InvalidPayload(format!("加密便携配置失败：{e}")))?;
    let tag = sealed.split_off(sealed.len().saturating_sub(TAG_LEN));
    let env = EncryptedConfigEnvelope {
        version: if envelope_version == 2 { 2 } else { 1 }, kdf: "scrypt".into(),
        salt: B64.encode(salt), iv: B64.encode(iv), tag: B64.encode(tag), data: B64.encode(sealed),
    };
    serde_json::to_string(&env).map_err(|e| SyncError::InvalidPayload(e.to_string()))
}

/// 解密并校验 Electron/Rust 兼容的 `litboard-config.enc` JSON 信封。
pub fn decrypt_portable_config(raw_json: &str, password: &str) -> Result<PortableConfigPayload, SyncError> {
    let env: EncryptedConfigEnvelope = serde_json::from_str(raw_json)
        .map_err(|_| SyncError::InvalidPayload("配置同步文件不是有效 JSON".into()))?;
    if (env.version != 1 && env.version != 2) || env.kdf != "scrypt" {
        return Err(SyncError::InvalidPayload("配置同步文件格式不受支持".into()));
    }
    let salt = B64.decode(&env.salt).map_err(|_| SyncError::InvalidPayload("salt 无效".into()))?;
    let iv = B64.decode(&env.iv).map_err(|_| SyncError::InvalidPayload("iv 无效".into()))?;
    let tag = B64.decode(&env.tag).map_err(|_| SyncError::InvalidPayload("tag 无效".into()))?;
    let mut combined = B64.decode(&env.data).map_err(|_| SyncError::InvalidPayload("data 无效".into()))?;
    let nonce = Nonce::try_from(iv.as_slice()).map_err(|_| SyncError::InvalidPayload("密文参数长度无效".into()))?;
    if tag.len() != TAG_LEN { return Err(SyncError::InvalidPayload("密文参数长度无效".into())); }
    combined.extend_from_slice(&tag);
    let key = derive_scrypt_key(password, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| SyncError::InvalidPayload("密钥长度无效".into()))?;
    let plain = cipher.decrypt(&nonce, combined.as_ref())
        .map_err(|_| SyncError::InvalidPayload("无法解密云端设置，请确认应用密码一致".into()))?;
    serde_json::from_slice(&plain).map_err(|e| SyncError::InvalidPayload(format!("配置内容无效：{e}")))
}

/// 非破坏合并本机与远端便携配置：远端非空密钥覆盖本机，远端空密钥绝不抹除本机密钥。
pub fn merge_portable_configs(
    local: &PortableConfigPayload,
    remote: &PortableConfigPayload,
) -> PortableConfigMerge {
    let prefer_remote = remote.updated_at >= local.updated_at;
    let mut merged = if prefer_remote { remote.clone() } else { local.clone() };
    if !remote.translator_api_key.is_empty() && local.translator_api_key.is_empty() {
        merged.translator_provider = remote.translator_provider.clone();
        merged.translator_model = remote.translator_model.clone();
        merged.translator_target = remote.translator_target.clone();
    }
    merged.translator_api_key = merge_secret(&local.translator_api_key, &remote.translator_api_key);
    merged.scigreat_api_key = merge_secret(&local.scigreat_api_key, &remote.scigreat_api_key);
    merged.easyscholar_api_key = merge_secret(&local.easyscholar_api_key, &remote.easyscholar_api_key);
    merged.embed_api_key = merge_secret(&local.embed_api_key, &remote.embed_api_key);
    merged.openalex_api_key = merge_secret(&local.openalex_api_key, &remote.openalex_api_key);
    merged.elsevier_api_key = merge_secret(&local.elsevier_api_key, &remote.elsevier_api_key);
    merged.tinyfish_api_key = merge_secret(&local.tinyfish_api_key, &remote.tinyfish_api_key);
    merged.semanticscholar_api_key = merge_secret(&local.semanticscholar_api_key, &remote.semanticscholar_api_key);
    merged.agent_providers = merge_agent_providers(&local.agent_providers, &remote.agent_providers, prefer_remote);
    let local_changed = !same_config_body(&merged, local);
    let remote_differs = !same_config_body(&merged, remote);
    if remote_differs {
        merged.updated_at = local.updated_at.max(remote.updated_at).saturating_add(1);
    }
    PortableConfigMerge { merged, should_upload_remote: remote_differs, local_changed }
}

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
    let config_url = join_url(&opts.folder_url, "config/litboard-config.enc");
    let resp = transport.execute(WebDavRequest {
        method: WebDavMethod::Get, url: config_url.clone(), headers: opts.headers.clone(), body: Vec::new(),
    })?;
    check_rate_limit(&resp, None, 0)?;
    if resp.status == 404 || resp.status == 409 {
        upload_encrypted_config(transport, opts, &config_url, local, password, created_dirs)?;
        return Ok(None);
    }
    if !resp.is_success() {
        return Err(SyncError::Transport(format!("读取云端加密配置失败（HTTP {}）", resp.status)));
    }
    let remote = decrypt_portable_config(resp.text()?, password)?;
    let outcome = merge_portable_configs(local, &remote);
    if outcome.should_upload_remote {
        upload_encrypted_config(transport, opts, &config_url, &outcome.merged, password, created_dirs)?;
    }
    Ok(outcome.local_changed.then_some(outcome.merged))
}

/// 确保 `config/` 目录存在并加密上传 `litboard-config.enc`。
fn upload_encrypted_config<T: WebDavTransport>(
    transport: &mut T,
    opts: &WebDavOptions,
    config_url: &str,
    payload: &PortableConfigPayload,
    password: &str,
    created_dirs: &mut BTreeSet<String>,
) -> Result<(), SyncError> {
    ensure_remote_folder_chain(transport, &opts.folder_url, "config", &opts.headers, created_dirs)?;
    let mut to_upload = payload.clone();
    if to_upload.updated_at <= 0 {
        to_upload.updated_at = crate::pacer::unix_now_ms() as i64;
    }
    let encrypted = encrypt_portable_config(&to_upload, password, 1)?;
    let mut headers = opts.headers.clone();
    headers.insert("Content-Type".into(), "application/json; charset=utf-8".into());
    let put = transport.execute(WebDavRequest {
        method: WebDavMethod::Put, url: config_url.to_owned(), headers, body: encrypted.into_bytes(),
    })?;
    check_rate_limit(&put, None, 0)?;
    if !put.is_success() {
        return Err(SyncError::Transport(format!("写入云端加密配置失败（HTTP {}）", put.status)));
    }
    Ok(())
}

/// 按 Node `crypto.scrypt` 默认参数派生 32 字节 AES-256 密钥。
fn derive_scrypt_key(password: &str, salt: &[u8]) -> Result<[u8; KEY_LEN], SyncError> {
    let params = ScryptParams::new(SCRYPT_LOG_N, SCRYPT_R, SCRYPT_P, KEY_LEN)
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let mut key = [0u8; KEY_LEN];
    scrypt(password.as_bytes(), salt, &params, &mut key)
        .map_err(|e| SyncError::InvalidPayload(format!("scrypt 派生密钥失败：{e}")))?;
    Ok(key)
}

/// 密钥字段合并规则：远端非空时采用远端，远端为空时保留本机。
fn merge_secret(local: &str, remote: &str) -> String {
    if !remote.is_empty() { remote.to_owned() } else { local.to_owned() }
}

/// 合并 AI 服务商列表并对各服务商保留非空 API Key。
fn merge_agent_providers(
    local: &[PortableAgentProvider],
    remote: &[PortableAgentProvider],
    prefer_remote: bool,
) -> Vec<PortableAgentProvider> {
    let primary = if prefer_remote && !remote.is_empty() { remote } else { local };
    let local_keys: BTreeMap<&str, &str> = local.iter().map(|p| (p.id.as_str(), p.api_key.as_str())).collect();
    let remote_keys: BTreeMap<&str, &str> = remote.iter().map(|p| (p.id.as_str(), p.api_key.as_str())).collect();
    primary.iter().map(|p| {
        let mut next = p.clone();
        let l = local_keys.get(p.id.as_str()).copied().unwrap_or("");
        let r = remote_keys.get(p.id.as_str()).copied().unwrap_or("");
        next.api_key = merge_secret(l, r);
        next
    }).collect()
}

/// 忽略 `updated_at` 比较两份便携配置正文是否一致。
fn same_config_body(a: &PortableConfigPayload, b: &PortableConfigPayload) -> bool {
    let mut x = a.clone();
    let mut y = b.clone();
    x.updated_at = 0;
    y.updated_at = 0;
    x == y
}

/// 默认 KDF 算法名。
fn default_kdf() -> String { "scrypt".into() }
/// 默认便携载荷版本号。
const fn default_payload_version() -> u16 { 2 }
