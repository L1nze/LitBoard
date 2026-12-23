//! 阶段 6 发布包核验：验证必需原生二进制、SHA-256 校验和与零 Electron/Node/preload 残留。

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const REQUIRED_FILES: &[&str] = &[
    "litboard-app.exe",
    "litboard-mcp.exe",
    "LICENSE",
    "THIRD-PARTY.md",
    "SHA256SUMS.txt",
    "release-manifest.json",
];

const FORBIDDEN_PATTERNS: &[&str] = &[
    "electron.exe",
    "node.exe",
    "app.asar",
    "preload.js",
    "icudtl.dat",
    "v8_context_snapshot.bin",
    "ffmpeg.dll",
    "d3dcompiler_47.dll",
];

/// 计算文件小写 SHA-256 十六进制串。
fn file_sha256(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 16384];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// 递归扫描发布目录，发现任意 Electron/Node/preload/旧 IPC 文件立即失败。
fn assert_no_legacy_runtime(dir: &Path) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("read_dir {}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if FORBIDDEN_PATTERNS.iter().any(|p| name == *p || name.ends_with(".asar")) {
            return Err(format!("forbidden legacy runtime artifact in release bundle: {}", path.display()));
        }
        if path.is_dir() {
            if name == "ipc" || name == "electron" || name == "node_modules" {
                return Err(format!("forbidden legacy directory in release bundle: {}", path.display()));
            }
            assert_no_legacy_runtime(&path)?;
        }
    }
    Ok(())
}

const CHECKSUM_REQUIRED: &[&str] = &[
    "litboard-app.exe",
    "litboard-mcp.exe",
    "LICENSE",
    "THIRD-PARTY.md",
];

/// 校验 `SHA256SUMS.txt` 中全部文件条目（防路径穿越并核对必需文件覆盖）。
fn verify_checksums(dir: &Path) -> Result<(), String> {
    let sums = fs::read_to_string(dir.join("SHA256SUMS.txt")).map_err(|e| e.to_string())?;
    let mut verified = std::collections::BTreeSet::new();
    for line in sums.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let clean = line.trim_start_matches('\u{feff}');
        let (expected, name) = clean.split_once("  ").ok_or_else(|| format!("bad checksum line: {clean}"))?;
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            return Err(format!("unsafe checksum entry path: {name}"));
        }
        let actual = file_sha256(&dir.join(name))?;
        if actual != expected {
            return Err(format!("sha256 mismatch for {name}: actual={actual}, expected={expected}"));
        }
        verified.insert(name.to_string());
    }
    for req in CHECKSUM_REQUIRED {
        if !verified.contains(*req) {
            return Err(format!("SHA256SUMS.txt missing required entry: {req}"));
        }
    }
    Ok(())
}

/// 校验 `SHA256SUMS.txt` 中记录的全部文件哈希与 manifest 声明。
pub fn verify_release_bundle(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("release dir missing: {}", dir.display()));
    }
    for req in REQUIRED_FILES {
        if !dir.join(req).is_file() {
            return Err(format!("missing required release file: {req}"));
        }
    }
    assert_no_legacy_runtime(dir)?;
    verify_checksums(dir)?;
    let manifest_raw = fs::read_to_string(dir.join("release-manifest.json")).map_err(|e| e.to_string())?;
    let manifest: Value = serde_json::from_str(manifest_raw.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    if manifest["containsElectron"].as_bool() != Some(false)
        || manifest["containsNodeRuntime"].as_bool() != Some(false)
        || manifest["containsPreloadOrLegacyIpc"].as_bool() != Some(false)
    {
        return Err("release-manifest.json must certify zero Electron/Node/preload runtime".into());
    }
    Ok(())
}
