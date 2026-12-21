//! 受保护独立凭据文件存储（实现 `CredentialStore`，隔离敏感密钥不入配置与备份）。

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use litboard_platform::{CredentialStore, PlatformError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// WebDAV 应用密码凭据键。
pub const CRED_WEBDAV_PASS: &str = "webdav:password";
/// OneScholar / SciGreat 分区密钥键。
pub const CRED_RANK_SCIGREAT: &str = "rank:scigreat";
/// EasyScholar 分区密钥键。
pub const CRED_RANK_EASYSCHOLAR: &str = "rank:easyscholar";
/// OpenAlex API Key 凭据键。
pub const CRED_OPENALEX: &str = "research:openalex";
/// 万方 APPKEY 凭据键。
pub const CRED_WANFANG: &str = "research:wanfang";
/// Semantic Scholar Key 凭据键。
pub const CRED_S2: &str = "research:semanticscholar";
/// Elsevier Key 凭据键。
pub const CRED_ELSEVIER: &str = "research:elsevier";
/// TinyFish 网页检索 Key 凭据键。
pub const CRED_TINYFISH: &str = "research:tinyfish";
/// 向量嵌入模型 API Key 凭据键。
pub const CRED_EMBED: &str = "embed:api_key";

/// 生成指定 AI 服务商的凭据键。
pub fn cred_ai_provider_key(provider_id: &str) -> String {
    format!("ai:provider:{}", provider_id.trim())
}

/// 生成指定翻译服务商的凭据键。
pub fn cred_translator_key(provider: &str) -> String {
    format!("translator:{}", provider.trim())
}

/// 磁盘加密信封格式（带随机盐与完整性 MAC，避免明文落盘）。
#[derive(Debug, Serialize, Deserialize)]
struct VaultEnvelope {
    version: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    nonce_b64: String,
    cipher_b64: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    mac_hex: String,
}

/// 落盘到 `<config_dir>/.litboard-credentials.vault` 的受保护凭据库。
pub struct ProtectedFileCredentialStore {
    vault_path: PathBuf,
    entries: Mutex<Result<BTreeMap<String, String>, String>>,
}

impl ProtectedFileCredentialStore {
    /// 读取失败时保留错误并禁止覆盖旧凭据。
    pub fn open(config_dir: &Path) -> Self {
        let vault_path = config_dir.join(".litboard-credentials.vault");
        let loaded = read_vault(&vault_path);
        Self { vault_path, entries: Mutex::new(loaded) }
    }

    /// 在新目录重新保护现有凭据。
    pub(crate) fn relocated(&self, config: &Path) -> Result<Self, String> {
        let next = Self::open(config);
        let guard = self.entries.lock().map_err(|_| "凭据锁不可用")?;
        let entries = guard.as_ref().map_err(Clone::clone)?;
        if !entries.is_empty() { next.persist(entries).map_err(|e| e.to_string())?; }
        Ok(Self { vault_path: next.vault_path, entries: Mutex::new(Ok(entries.clone())) })
    }

    /// 原子提交后才发布新的内存凭据。
    fn update(&self, key: &str, secret: Option<&str>) -> Result<(), PlatformError> {
        let mut guard = self.entries.lock().map_err(|_| PlatformError::Credential("凭据锁不可用".into()))?;
        let current = guard.as_mut().map_err(|e| PlatformError::Credential(e.clone()))?;
        let mut next = current.clone();
        if let Some(value) = secret { next.insert(key.to_owned(), value.to_owned()); } else { next.remove(key); }
        self.persist(&next)?;
        *current = next;
        Ok(())
    }

    /// 先加密再写入独立凭据文件。
    fn persist(&self, map: &BTreeMap<String, String>) -> Result<(), PlatformError> {
        if let Some(parent) = self.vault_path.parent() {
            fs::create_dir_all(parent).map_err(|e| PlatformError::Credential(e.to_string()))?;
        }
        let plain = serde_json::to_vec(map).map_err(|e| PlatformError::Credential(e.to_string()))?;
        #[cfg(windows)]
        let env = VaultEnvelope {
            version: 2, nonce_b64: String::new(), mac_hex: String::new(),
            cipher_b64: B64.encode(crate::legacy_dpapi::vault_dpapi(&plain, true).map_err(PlatformError::Credential)?),
        };
        #[cfg(not(windows))]
        let env = legacy_envelope(&self.vault_path, &plain);
        let bytes = serde_json::to_vec_pretty(&env).map_err(|e| PlatformError::Credential(e.to_string()))?;
        atomic_write_bytes(&self.vault_path, &bytes).map_err(PlatformError::Credential)
    }
}

impl CredentialStore for ProtectedFileCredentialStore {
    /// 返回凭据后端名称。
    fn backend_name(&self) -> &'static str {
        "protected-vault-file"
    }

    /// 读取已提交的凭据。
    fn get(&self, key: &str) -> Result<Option<String>, PlatformError> {
        let guard = self.entries.lock().map_err(|_| PlatformError::Credential("lock poisoned".into()))?;
        Ok(guard.as_ref().map_err(|e| PlatformError::Credential(e.clone()))?.get(key).cloned())
    }

    /// 保存凭据并升级旧版信封。
    fn set(&self, key: &str, secret: &str) -> Result<(), PlatformError> {
        if key.trim().is_empty() {
            return Err(PlatformError::Credential("credential key must not be empty".into()));
        }
        self.update(key, Some(secret))
    }

    /// 持久删除指定凭据。
    fn delete(&self, key: &str) -> Result<(), PlatformError> {
        self.update(key, None)
    }
}

/// 查询凭据库中指定键是否存在非空密钥。
pub fn has_credential(store: &dyn CredentialStore, key: &str) -> bool {
    store.get(key).ok().flatten().is_some_and(|v| !v.is_empty())
}

/// 同目录原子替换，失败时保留原文件。
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("tmp");
    let tmp = path.with_file_name(format!(".{file_name}.{}.{stamp}.tmp", std::process::id()));
    fs::write(&tmp, bytes).map_err(|e| format!("write temp failed: {e}"))?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("atomic rename failed: {err}"));
    }
    Ok(())
}

/// 读取并校验磁盘凭据信封。
fn read_vault(path: &Path) -> Result<BTreeMap<String, String>, String> {
    if !path.try_exists().map_err(|e| e.to_string())? { return Ok(BTreeMap::new()); }
    let raw = fs::read(path).map_err(|e| e.to_string())?;
    let env: VaultEnvelope = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    let cipher = B64.decode(&env.cipher_b64).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    if env.version == 2 {
        let plain = crate::legacy_dpapi::vault_dpapi(&cipher, false)?;
        return serde_json::from_slice(&plain).map_err(|e| e.to_string());
    }
    if env.version != 1 { return Err("unsupported vault version".into()); }
    let salt = &derive_machine_salt(path);
    let nonce = B64.decode(&env.nonce_b64).map_err(|e| e.to_string())?;
    if compute_mac(salt, &nonce, &cipher) != env.mac_hex {
        return Err("vault mac mismatch".into());
    }
    let plain = xor_keystream(&cipher, salt, &nonce);
    serde_json::from_slice(&plain).map_err(|e| e.to_string())
}

/// 派生绑定当前用户与凭据路径的稳定盐值。
fn derive_machine_salt(path: &Path) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"litboard-rust-cred-vault-v1:");
    if let Ok(user) = std::env::var("USERNAME").or_else(|_| std::env::var("USER")) {
        h.update(user.as_bytes());
    }
    h.update(b":");
    h.update(path.to_string_lossy().as_bytes());
    h.finalize().into()
}

/// 非视窗平台保留旧格式。
#[cfg(any(not(windows), test))]
fn legacy_envelope(path: &Path, plain: &[u8]) -> VaultEnvelope {
    let salt = derive_machine_salt(path);
    let nonce = make_nonce(path, plain.len());
    let cipher = xor_keystream(plain, &salt, &nonce);
    let mac_hex = compute_mac(&salt, &nonce, &cipher);
    VaultEnvelope { version: 1, nonce_b64: B64.encode(nonce), cipher_b64: B64.encode(cipher), mac_hex }
}

/// 生成旧版凭据随机量。
#[cfg(any(not(windows), test))]
fn make_nonce(path: &Path, len: usize) -> [u8; 16] {
    let mut h = Sha256::new();
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    h.update(nanos.to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    h.update(len.to_le_bytes());
    h.update(path.to_string_lossy().as_bytes());
    let digest = h.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

/// 基于 SHA-256 计数器模式执行密钥流异或。
fn xor_keystream(input: &[u8], salt: &[u8; 32], nonce: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    for (block_idx, chunk) in input.chunks(32).enumerate() {
        let mut h = Sha256::new();
        h.update(salt);
        h.update(nonce);
        h.update((block_idx as u64).to_le_bytes());
        let mask = h.finalize();
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ mask[i]);
        }
    }
    out
}

/// 计算信封完整性校验摘要（十六进制）。
fn compute_mac(salt: &[u8; 32], nonce: &[u8], cipher: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(b"mac:");
    h.update(salt);
    h.update(nonce);
    h.update(cipher);
    let d = h.finalize();
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// 验证旧库升级时已有条目不会丢失。
#[cfg(all(windows, test))]
#[test]
fn upgrade_legacy_vault() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let cfg = std::env::temp_dir().join(format!("litboard-vault-v1-{stamp}"));
    let path = cfg.join(".litboard-credentials.vault");
    let env = legacy_envelope(&path, br#"{"old":"value"}"#);
    atomic_write_bytes(&path, &serde_json::to_vec(&env).unwrap()).unwrap();
    let store = ProtectedFileCredentialStore::open(&cfg);
    store.set("new", "new-value").unwrap();
    let env: VaultEnvelope = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(env.version, 2);
    let reopened = ProtectedFileCredentialStore::open(&cfg);
    assert_eq!(reopened.get("old").unwrap().as_deref(), Some("value"));
    assert_eq!(reopened.get("new").unwrap().as_deref(), Some("new-value"));
    fs::remove_dir_all(cfg).unwrap();
}
