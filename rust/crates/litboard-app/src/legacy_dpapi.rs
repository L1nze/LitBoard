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
#[cfg(windows)]
pub(crate) fn vault_dpapi(input: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let action = if protect { "Protect" } else { "Unprotect" };
    let script = format!("$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Security;\
        $b=[Convert]::FromBase64String([Console]::In.ReadToEnd());\
        $out=[Security.Cryptography.ProtectedData]::{action}($b,$null,'CurrentUser');\
        [Console]::Write([Convert]::ToBase64String($out))");
    let mut child = Command::new(system_powershell()?)
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .creation_flags(0x0800_0000).spawn().map_err(|e| e.to_string())?;
    let write = child.stdin.take().ok_or("凭据管道不可用")?.write_all(B64.encode(input).as_bytes());
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    write.map_err(|e| e.to_string())?;
    if !output.status.success() || output.stdout.is_empty() { return Err(format!("DPAPI {action} 失败")); }
    B64.decode(output.stdout).map_err(|e| e.to_string())
}

/// 固定系统程序位置，避免搜索当前目录。
#[cfg(windows)]
fn system_powershell() -> Result<std::path::PathBuf, String> {
    let root = std::env::var_os("SystemRoot").ok_or("缺少系统目录")?;
    Ok(Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
}

/// 使用系统凭据保护服务批量解封。
#[cfg(windows)]
fn unprotect_dpapi_bytes_batch(jobs: &BTreeMap<String, String>) -> BTreeMap<String, Vec<u8>> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const PS: &str = concat!(
        "[Console]::InputEncoding=[Text.Encoding]::UTF8;[Console]::OutputEncoding=[Text.Encoding]::UTF8;",
        "Add-Type -AssemblyName System.Security;$in=ConvertFrom-Json ([Console]::In.ReadToEnd());$out=@{};",
        "foreach($p in $in.PSObject.Properties){try{$b=[Convert]::FromBase64String([string]$p.Value);",
        "$u=[Security.Cryptography.ProtectedData]::Unprotect($b,$null,'CurrentUser');",
        "$out[$p.Name]=[Convert]::ToBase64String($u)}catch{}};ConvertTo-Json $out -Compress"
    );
    if jobs.is_empty() { return BTreeMap::new(); }
    let Ok(payload) = serde_json::to_vec(jobs) else { return BTreeMap::new(); };
    let Ok(ps) = system_powershell() else { return BTreeMap::new() };
    let Ok(mut child) = Command::new(ps)
        .args(["-NoProfile", "-NonInteractive", "-Command", PS])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW).spawn()
    else { return BTreeMap::new(); };
    if let Some(mut stdin) = child.stdin.take() { let _ = stdin.write_all(&payload); }
    let Ok(output) = child.wait_with_output() else { return BTreeMap::new(); };
    if !output.status.success() { return BTreeMap::new(); }
    let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(String::from_utf8_lossy(&output.stdout).trim()) else {
        return BTreeMap::new();
    };
    map.into_iter().filter_map(|(k, v)| B64.decode(v).ok().map(|b| (k, b))).collect()
}

/// 非 Windows 平台跳过 DPAPI 解密。
#[cfg(not(windows))]
fn unprotect_dpapi_bytes_batch(_jobs: &BTreeMap<String, String>) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::new()
}
