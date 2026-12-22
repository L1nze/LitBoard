//! 构建脚本：当 `rust/vendor/pdfium/pdfium.dll` 存在时复制到目标二进制目录，确保测试与运行时开箱加载。

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let dll_src = manifest_dir.join("../../vendor/pdfium/pdfium.dll");
    println!("cargo:rerun-if-changed={}", dll_src.display());
    println!("cargo:rerun-if-env-changed=PROFILE");
    write_embedded_pdfium_stub(&dll_src);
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

/// 生成 `OUT_DIR/embedded_pdfium.rs`：仅 Release Windows 嵌入 `pdfium.dll`，避免膨胀调试与测试产物。
fn write_embedded_pdfium_stub(dll_src: &Path) {
    let Ok(out_dir) = env::var("OUT_DIR") else { return };
    let is_release = env::var("PROFILE").as_deref() == Ok("release");
    let is_windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let body = if is_release && is_windows && dll_src.is_file() {
        let abs = fs::canonicalize(dll_src).unwrap_or_else(|_| dll_src.to_path_buf());
        let raw = abs.to_string_lossy();
        let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        format!("pub const EMBEDDED_PDFIUM_DLL: Option<&[u8]> = Some(include_bytes!(r#\"{clean}\"#));\n")
    } else {
        "pub const EMBEDDED_PDFIUM_DLL: Option<&[u8]> = None;\n".to_string()
    };
    let _ = fs::write(Path::new(&out_dir).join("embedded_pdfium.rs"), body);
}

/// 从 `OUT_DIR` 向上定位包含 `build` 子目录的 `target/<profile>` 目录（兼容新旧 Cargo build-dir 布局）。
fn resolve_profile_dir() -> Option<PathBuf> {
    let out = PathBuf::from(env::var("OUT_DIR").ok()?);
    for anc in out.ancestors() {
        if anc.file_name().is_some_and(|n| n == "build") {
            return anc.parent().map(Path::to_path_buf);
        }
    }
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
