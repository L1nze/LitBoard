//! 快照文件 SHA-256 哈希与 Gzip 压缩/解压基础 IO 辅助。

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

/// 计算文件的 SHA-256 十六进制哈希与字节大小。
pub fn sha256_file(path: &Path) -> Result<(String, u64), String> {
    let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 16384];
    let mut total = 0_u64;
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    let hex = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((hex, total))
}

/// 将文件以内容寻址方式写入对象仓（已存在则跳过）。
pub(crate) fn store_content_object(src: &Path, dst: &Path) -> Result<(), String> {
    if dst.exists() {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::copy(src, dst).map_err(|e| e.to_string())?;
    Ok(())
}

/// 使用 gzip level 1 压缩单文件。
pub(crate) fn gzip_file(src: &Path, dst: &Path) -> Result<(), String> {
    let mut input = File::open(src).map_err(|e| e.to_string())?;
    let output = File::create(dst).map_err(|e| e.to_string())?;
    let mut enc = GzEncoder::new(output, Compression::fast());
    std::io::copy(&mut input, &mut enc).map_err(|e| e.to_string())?;
    enc.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// 解压 gzip 文件并刷新落盘。
pub(crate) fn gunzip_file(src: &Path, dst: &Path) -> Result<(), String> {
    let input = File::open(src).map_err(|e| e.to_string())?;
    let mut dec = GzDecoder::new(input);
    let mut output = File::create(dst).map_err(|e| e.to_string())?;
    std::io::copy(&mut dec, &mut output).map_err(|e| e.to_string())?;
    output.flush().map_err(|e| e.to_string())?;
    Ok(())
}
