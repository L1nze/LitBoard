//! Release 单文件内嵌 `pdfium.dll` 按需释放模块：仅首次打开 PDF 且外部无库时原子释放到本机缓存目录。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/embedded_pdfium.rs"));

/// 若当前构建内嵌了 `pdfium.dll`，按内容指纹原子释放到本机运行时缓存目录并返回路径。
pub(crate) fn extract_embedded_pdfium() -> Option<PathBuf> {
    let bytes = EMBEDDED_PDFIUM_DLL?;
    let dir = runtime_cache_dir();
    fs::create_dir_all(&dir).ok()?;
    let target = dir.join(format!("pdfium-{}-{:016x}.dll", bytes.len(), fnv1a64(bytes)));
    if is_valid_cached_file(&target, bytes.len()) {
        return Some(target);
    }
    write_atomic_dll(&dir, &target, bytes).then_some(target)
}

/// 返回存放释放后运行时动态库的本机缓存目录。
fn runtime_cache_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("LitBoardRust")
        .join("runtime")
}

/// 校验已缓存的动态库长度是否匹配内嵌字节。
fn is_valid_cached_file(path: &Path, expected_len: usize) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.len() == expected_len as u64)
        .unwrap_or(false)
}

/// 通过同目录临时文件与原子重命名写入动态库，避免并发竞态留下半截文件。
fn write_atomic_dll(dir: &Path, target: &Path, bytes: &[u8]) -> bool {
    let tmp = dir.join(format!("pdfium-{}.tmp", std::process::id()));
    if fs::write(&tmp, bytes).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    if fs::rename(&tmp, target).is_ok() {
        return true;
    }
    let _ = fs::remove_file(&tmp);
    is_valid_cached_file(target, bytes.len())
}

/// 计算 64 位 FNV-1a 内容指纹，避免引入额外构建期哈希依赖。
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
