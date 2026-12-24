//! 跨设备加密便携配置 `config/litboard-config.enc`（兼容 Electron scrypt + AES-256-GCM）。

use crate::SyncError;
#[path = "config_transfer.rs"]
mod transfer;
pub use transfer::sync_portable_config;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use scrypt::{Params as ScryptParams, scrypt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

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
    #[serde(flatten, deserialize_with = "read_extra", serialize_with = "write_extra")]
    pub extra: BTreeMap<String, Value>,
}

impl PortableAgentProvider {
    /// 兼容旧服务商协议字段。
    pub fn effective_protocol(&self) -> &str {
        match self.protocol.as_str() {
            "openai_chat" | "openai_responses" | "anthropic" => &self.protocol,
            "chat" => "openai_chat", "responses" => "openai_responses", "messages" => "anthropic",
            _ => match self.extra.get("dialect").and_then(Value::as_str) {
                Some("responses") => "openai_responses",
                Some("messages") => "anthropic",
                Some("chat") => "openai_chat",
                _ if self.base_url.to_ascii_lowercase().contains("anthropic") => "anthropic",
                _ => "openai_chat",
            },
        }
    }

    /// 核对服务商身份和密钥绑定地址。
    pub fn same_endpoint(&self, other: &Self) -> bool {
        self.id == other.id && self.base_url.trim().trim_end_matches('/') == other.base_url.trim().trim_end_matches('/')
            && self.effective_protocol() == other.effective_protocol()
    }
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
    #[serde(alias = "activeProvider", alias = "activeId")]
    pub agent_active_provider_id: String,
    /// OpenAlex 联系邮箱。
    pub openalex_email: String,
    /// OpenAlex API Key。
    pub openalex_api_key: String,
    /// Elsevier API Key。
    pub elsevier_api_key: String,
    /// Semantic Scholar API Key。
    pub semanticscholar_api_key: String,
    /// 期刊分区服务商。
    pub rank_provider: String,
    /// Zotero 云附件目录名。
    pub zotero_web_dav_folder: String,
    /// PDF 重命名模板。
    pub rename_template: String,
    /// 保留未知配置，排除已停用的嵌入服务。
    #[serde(flatten, deserialize_with = "read_extra", serialize_with = "write_extra")]
    pub extra: BTreeMap<String, Value>,
    /// 首次拉取优先采用云端已配置的便携选择。
    #[serde(skip)]
    pub prefer_remote_on_first_pull: bool,
    /// 返回同步结果时记录发起任务的本机版本。
    #[serde(skip)]
    pub source_revision: Option<i64>,
}

impl PortableConfigPayload {
    /// 排除已停用的扩展配置。
    pub fn retain_supported_extensions(&mut self) {
        self.extra.retain(|key, _| supported_extra(key));
        for p in &mut self.agent_providers { p.extra.retain(|key, _| supported_extra(key)); }
    }
}

/// 忽略旧版嵌入模型和凭据字段。
fn supported_extra(key: &str) -> bool {
    let key = key.to_ascii_lowercase().replace('_', "");
    !key.starts_with("embedding") && !key.starts_with("tinyfish")
        && !matches!(key.as_str(), "websearchenabled" | "embedapikey" | "embedbaseurl" | "embedprovider" | "embedmodel" | "embedapikeyhint" | "embedusagetotals")
}

/// 防止扁平化扩展字段重新引入旧配置。
fn read_extra<'de, D: serde::Deserializer<'de>>(input: D) -> Result<BTreeMap<String, Value>, D::Error> {
    let mut fields = BTreeMap::<String, Value>::deserialize(input)?;
    fields.retain(|key, _| supported_extra(key));
    Ok(fields)
}

/// 写入云端配置时再次过滤扩展字段。
fn write_extra<S: serde::Serializer>(fields: &BTreeMap<String, Value>, output: S) -> Result<S::Ok, S::Error> {
    output.collect_map(fields.iter().filter(|(key, _)| supported_extra(key)))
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

#[path = "portable_merge.rs"]
mod merge;
pub use merge::merge_portable_configs;


/// 按 Node `crypto.scrypt` 默认参数派生 32 字节 AES-256 密钥。
fn derive_scrypt_key(password: &str, salt: &[u8]) -> Result<[u8; KEY_LEN], SyncError> {
    let params = ScryptParams::new(SCRYPT_LOG_N, SCRYPT_R, SCRYPT_P, KEY_LEN)
        .map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    let mut key = [0u8; KEY_LEN];
    scrypt(password.as_bytes(), salt, &params, &mut key)
        .map_err(|e| SyncError::InvalidPayload(format!("scrypt 派生密钥失败：{e}")))?;
    Ok(key)
}

/// 默认 KDF 算法名。
fn default_kdf() -> String { "scrypt".into() }
/// 默认便携载荷版本号。
const fn default_payload_version() -> u16 { 2 }
