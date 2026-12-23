//! Electron `safeStorage`（Chromium `Local State` + `v10` AES-256-GCM 及原生 DPAPI）批量解密。

#![forbid(unsafe_code)]

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// 批量解密 Electron `integrations.json` 密文（同时兼容 Chromium `v10` 与裸 DPAPI）。
pub(crate) fn decrypt_electron_secrets(
    encrypted: &BTreeMap<String, String>,
    config_dir: &Path,
    bootstrap_dir: Option<&Path>,
) -> BTreeMap<String, String> {
    if encrypted.is_empty() {
        return BTreeMap::new();
    }
    let (v10_items, raw_dpapi, mut dpapi_jobs) = classify_ciphertexts(encrypted);
    let master_slots = collect_local_state_keys(config_dir, bootstrap_dir, &mut dpapi_jobs);
    let unprotected = unprotect_dpapi_bytes_batch(&dpapi_jobs);
    let master_keys: Vec<[u8; 32]> = master_slots
        .iter()
        .filter_map(|k| unprotected.get(k))
        .filter_map(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
        .collect();
    let mut out = BTreeMap::new();
    for (slot, raw) in v10_items {
        if let Some(plain) = decrypt_v10_with_keys(&raw, &master_keys) {
            out.insert(slot, plain);
        }
    }
    for slot in raw_dpapi {
        if let Some(bytes) = unprotected.get(&slot)
            && let Ok(s) = String::from_utf8(bytes.clone())
            && !s.is_empty()
        {
            out.insert(slot, s);
        }
    }
    out
}

type ClassifiedSecrets = (Vec<(String, Vec<u8>)>, Vec<String>, BTreeMap<String, String>);

/// 区分 `v10` AES-256-GCM 密文与直接 DPAPI 密文。
fn classify_ciphertexts(encrypted: &BTreeMap<String, String>) -> ClassifiedSecrets {
    let (mut v10_items, mut raw_slots, mut jobs) = (Vec::new(), Vec::new(), BTreeMap::new());
    for (slot, b64) in encrypted {
        let Ok(bytes) = B64.decode(b64.trim()) else { continue };
        if bytes.starts_with(b"v10") && bytes.len() >= 3 + 12 + 16 {
            v10_items.push((slot.clone(), bytes));
        } else {
            raw_slots.push(slot.clone());
            jobs.insert(slot.clone(), b64.trim().to_owned());
        }
    }
    (v10_items, raw_slots, jobs)
}

/// 仅读取调用方明确指定的密钥目录。
fn collect_local_state_keys(
    config_dir: &Path,
    bootstrap_dir: Option<&Path>,
    jobs: &mut BTreeMap<String, String>,
) -> Vec<String> {
    let candidates = [Some(config_dir), bootstrap_dir];
    let mut keys = Vec::new();
    for (idx, dir) in candidates.into_iter().flatten().enumerate() {
        let Ok(text) = fs::read_to_string(dir.join("Local State")) else { continue };
        let Ok(val) = serde_json::from_str::<Value>(&text) else { continue };
        let Some(enc_b64) = val.pointer("/os_crypt/encrypted_key").and_then(Value::as_str) else { continue };
        let Ok(raw) = B64.decode(enc_b64.trim()) else { continue };
        if let Some(dpapi_blob) = raw.strip_prefix(b"DPAPI") {
            let slot = format!("__os_crypt_master_{idx}");
            jobs.insert(slot.clone(), B64.encode(dpapi_blob));
            keys.push(slot);
        }
    }
    keys
}

/// 使用候选 32 字节主密钥解密 Chromium `v10`（`v10` + 12B Nonce + 密文含 16B Tag）。
pub(crate) fn decrypt_v10_with_keys(blob: &[u8], keys: &[[u8; 32]]) -> Option<String> {
    if !blob.starts_with(b"v10") || blob.len() < 3 + 12 + 16 {
        return None;
    }
    let nonce = Nonce::try_from(blob.get(3..15)?).ok()?;
    let ciphertext = &blob[15..];
    for key in keys {
        let Ok(cipher) = Aes256Gcm::new_from_slice(key) else { continue };
        if let Ok(plain) = cipher.decrypt(&nonce, ciphertext)
            && let Ok(text) = String::from_utf8(plain)
            && !text.is_empty()
        {
            return Some(text);
        }
    }
    None
}

/// 通过本机系统组件保护或解封凭据。
/// 直接调用当前用户的 Windows 数据保护服务。
#[cfg(windows)]
pub(crate) fn vault_dpapi(input: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    use windows_dpapi::{Scope, decrypt_data, encrypt_data};
    if input.is_empty() || input.len() > u32::MAX as usize {
        return Err("凭据数据长度无效".into());
    }
    let operation = if protect { encrypt_data } else { decrypt_data };
    operation(input, Scope::User, None).map_err(|e| e.to_string())
}

/// 使用同一用户范围读取旧版配置。
#[cfg(windows)]
fn unprotect_dpapi_bytes_batch(jobs: &BTreeMap<String, String>) -> BTreeMap<String, Vec<u8>> {
    jobs.iter().filter_map(|(slot, raw)| {
        let cipher = B64.decode(raw).ok()?;
        let plain = vault_dpapi(&cipher, false).ok()?;
        Some((slot.clone(), plain))
    }).collect()
}

/// 非 Windows 平台跳过 DPAPI 解密。
#[cfg(not(windows))]
fn unprotect_dpapi_bytes_batch(_jobs: &BTreeMap<String, String>) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::new()
}
