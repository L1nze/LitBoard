//! Release 单文件内嵌 `pdfium.dll` 按需释放模块：仅首次打开 PDF 且外部无库时原子释放到本机缓存目录。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/embedded_pdfium.rs"));

#[cfg(test)]
const DLL: Option<(&[u8], u64, &str)> = None;

/// 发布版只使用已复核的内嵌库。
pub(super) fn embedded() -> Option<std::io::Result<(PathBuf, fs::File)>> {
    let (data, len, hash) = DLL?;
    let path = runtime_cache_dir().join(format!("pdfium-{len}-{hash}.dll"));
    Some(unpack(&path, data, len, hash).map(|file| (path, file)))
}

/// 校验内容并持有只读句柄直到绑定完成。
fn checked(path: &Path, len: u64, expected: &str) -> std::io::Result<fs::File> {
    use sha2::{Digest, Sha256};
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
    let mut file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != len {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut hash = digest_io::IoWrapper(Sha256::new());
    if std::io::copy(&mut file, &mut hash)? != len || hex::encode(hash.0.finalize()) != expected {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

/// 限量解压并校验并发写入的最终文件。
fn unpack(path: &Path, data: &[u8], len: u64, hash: &str) -> std::io::Result<fs::File> {
    use std::io::Read;
    if let Ok(file) = checked(path, len, hash) { return Ok(file); }
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let lock = fs::File::options().write(true).create(true).truncate(false).open(path.with_extension("lock"))?;
    lock.lock()?;
    if let Ok(file) = checked(path, len, hash) { return Ok(file); }
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let mut decoder = flate2::read::GzDecoder::new(data).take(len + 1);
    if std::io::copy(&mut decoder, &mut tmp)? != len {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let tmp = tmp.into_temp_path();
    checked(&tmp, len, hash)?;
    if let Err(err) = tmp.persist(path) {
        return checked(path, len, hash).map_err(|_| err.error);
    }
    checked(path, len, hash)
}

/// 返回存放释放后运行时动态库的本机缓存目录。
fn runtime_cache_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("LitBoardRust")
        .join("runtime")
}

/// 验证缓存命中不会再次解压。
#[test]
fn cache_reuse() {
    use std::io::{Read, repeat};
    use sha2::{Digest, Sha256};
    let hash = hex::encode(Sha256::digest([1; 20]));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.dll");
    let mut bytes = Vec::new();
    flate2::read::GzEncoder::new(repeat(1).take(20), Default::default()).read_to_end(&mut bytes).unwrap();
    assert!(unpack(&path, &[], 20, &hash).is_err());
    assert!(unpack(&path, &bytes, 19, &hash).is_err());
    assert!(unpack(&path, &bytes, 20, "invalid").is_err());
    fs::write(&path, [2; 20]).unwrap();
    std::thread::scope(|scope| {
        for _ in 0..6 { scope.spawn(|| { unpack(&path, &bytes, 20, &hash).unwrap(); }); }
    });
    unpack(&path, &[], 20, &hash).unwrap();
    assert_eq!(fs::read(path).unwrap(), [1; 20]);
}
