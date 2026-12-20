//! 构建脚本：当 `rust/vendor/pdfium/pdfium.dll` 存在时复制到目标二进制目录，确保测试与运行时开箱加载。

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let dll_src = manifest_dir.join("../../vendor/pdfium/pdfium.dll");
    println!("cargo:rerun-if-changed={}", dll_src.display());
    if !dll_src.is_file() {
        return;
    }
    let Some(profile_dir) = resolve_profile_dir() else { return };
    copy_if_needed(&dll_src, &profile_dir.join("pdfium.dll"));
    let deps_dir = profile_dir.join("deps");
    if deps_dir.is_dir() {
        copy_if_needed(&dll_src, &deps_dir.join("pdfium.dll"));
    }
}

/// 从 `OUT_DIR` 向上回溯定位 Cargo 的 `target/<profile>` 目录。
fn resolve_profile_dir() -> Option<PathBuf> {
    let out = PathBuf::from(env::var("OUT_DIR").ok()?);
    out.ancestors().nth(3).map(Path::to_path_buf)
}

/// 仅当目标缺失或文件大小不一致时复制 `pdfium.dll`，避免无谓重拷。
fn copy_if_needed(src: &Path, dst: &Path) {
    let same = fs::metadata(src)
        .ok()
        .zip(fs::metadata(dst).ok())
        .is_some_and(|(a, b)| a.len() == b.len());
    if !same {
        let _ = fs::copy(src, dst);
    }
}
