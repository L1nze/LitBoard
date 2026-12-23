//! 构建脚本：当 `rust/vendor/pdfium/pdfium.dll` 存在时复制到目标二进制目录，确保测试与运行时开箱加载。

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// 准备本地动态库。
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

/// 发布版生成压缩资源与缓存键。
fn write_embedded_pdfium_stub(src: &Path) {
    use flate2::{Compression, write::GzEncoder};
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let embed = env::var("PROFILE").as_deref() == Ok("release")
        && env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let value = if embed {
        let bytes = fs::read(src).unwrap();
        let mut gz = GzEncoder::new(fs::File::create(out.join("pdfium.dll.gz")).unwrap(), Compression::best());
        gz.write_all(&bytes).unwrap();
        gz.finish().unwrap();
        let hash = format!("{:x}", Sha256::digest(&bytes));
        format!(r#"Some((include_bytes!("pdfium.dll.gz"), {}, "{hash}"))"#, bytes.len())
    } else {
        "None".into()
    };
    let body = format!("#[cfg(not(test))] const DLL: Option<(&[u8], u64, &str)> = {value};");
    fs::write(out.join("embedded_pdfium.rs"), body).unwrap();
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
