//! 首次推理前查找或校验并安装固定版本的 ONNX Runtime。
#![forbid(unsafe_code)]
use crate::OcrError;
use sha2::{Digest, Sha256};
use std::{env, fs, io::{Read, Seek, Write}, path::{Path, PathBuf}, sync::Mutex};

const URL: &str = "https://github.com/microsoft/onnxruntime/releases/download/v1.22.0/onnxruntime-win-x64-1.22.0.zip";
const ZIP_HASH: &str = "174c616efc0271194488642a72f1a514e01487da4dfe84c49296d66e40ebe0da";
const DLL_HASH: &str = "579b636403983254346a5c1d80bd28f1519cd1e284cd204f8d4ff41f8d711559";
const ZIP_BYTES: u64 = 72_368_545;
const DLL: &str = "onnxruntime.dll";

/// 校验固定摘要。
fn verify(bytes: &[u8], expected: &str) -> std::io::Result<()> {
    if hex::encode(Sha256::digest(bytes)) != expected {
        return Err(std::io::Error::other("ONNX Runtime SHA-256 校验失败"));
    }
    Ok(())
}

/// 优先使用显式路径，再检查缓存和安装目录。
fn discover(custom: Option<PathBuf>, cache: &Path, exe: &Path) -> Option<PathBuf> {
    custom.into_iter().chain([cache.to_owned(), exe.with_file_name(DLL)]).find(|p| p.is_file())
}

/// 仅允许官方发布站和公网下载节点。
fn download() -> Result<fs::File, Box<dyn std::error::Error>> {
    use litboard_net::{validate_url, UrlPolicy};
    let mut url = URL.to_owned();
    for _ in 0..4 {
        let p = validate_url(&url, UrlPolicy::PublicHttpsOnly)?;
        if !matches!(p.host.as_str(), "github.com" | "release-assets.githubusercontent.com" | "objects.githubusercontent.com")
            || !matches!(p.port, None | Some(443)) { return Err("下载来源无效".into()); }
        let response = litboard_net::builtin_request("GET", &url, 180)?.call()?;
        if response.status() == 200 {
            return verified_archive(response.into_reader()).map_err(Into::into);
        }
        if !matches!(response.status(), 301 | 302 | 303 | 307 | 308) { return Err("下载响应无效".into()); }
        url = response.header("Location").ok_or("重定向无效")?.to_owned();
    }
    Err("重定向过多".into())
}

/// 限长写入临时文件，验证完整归档后再解压。
fn verified_archive(reader: impl Read) -> std::io::Result<fs::File> {
    let mut file = tempfile::tempfile()?;
    if std::io::copy(&mut reader.take(ZIP_BYTES + 1), &mut file)? != ZIP_BYTES {
        return Err(std::io::Error::other("ONNX Runtime 归档长度错误"));
    }
    file.rewind()?;
    let mut hash = digest_io::IoWrapper(Sha256::new());
    std::io::copy(&mut file, &mut hash)?;
    if hex::encode(hash.0.finalize()) != ZIP_HASH {
        return Err(std::io::Error::other("ONNX Runtime 归档校验失败"));
    }
    file.rewind()?;
    Ok(file)
}

/// 仅提取指定动态库并原子落盘。
fn install(cache: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if !cfg!(all(windows, target_arch = "x86_64")) { return Err("请配置 ORT_DYLIB_PATH".into()); }
    let dir = cache.parent().ok_or("缓存路径无效")?;
    fs::create_dir_all(dir)?;
    let lock = fs::File::options().create(true).truncate(false).write(true).open(cache.with_extension("lock"))?;
    lock.lock()?;
    if checked_runtime(cache).is_ok() { return Ok(()); }
    let mut archive = zip::ZipArchive::new(download()?)?;
    let mut bytes = Vec::new();
    archive.by_name("onnxruntime-win-x64-1.22.0/lib/onnxruntime.dll")?
        .take(64 << 20).read_to_end(&mut bytes)?;
    verify(&bytes, DLL_HASH)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&bytes)?;
    tmp.into_temp_path().persist(cache)?;
    Ok(())
}

/// 只在实际加载推理会话时执行一次。
pub(super) fn initialize(model: &Path) -> Result<(), OcrError> {
    static READY: Mutex<bool> = Mutex::new(false);
    let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
    if !*ready {
        load(model).map_err(|e| OcrError::Engine(e.to_string()))?;
        *ready = true;
    }
    Ok(())
}

/// 加载前复核缓存，避免使用篡改文件。
fn load(model: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let cache = model.with_file_name("onnxruntime").join(DLL);
    let custom = env::var_os("ORT_DYLIB_PATH").map(PathBuf::from);
    if custom.as_ref().is_some_and(|p| !p.is_file()) { return Err("ORT_DYLIB_PATH 无效".into()); }
    let path = match discover(custom, &cache, &env::current_exe()?) {
        Some(path) => path,
        None => { install(&cache)?; cache.clone() }
    };
    let absolute = path.canonicalize()?;
    let _guard = checked_runtime(&absolute)?;
    if !ort::init_from(&absolute)?.commit() { return Err("ORT 已由其他配置初始化".into()); }
    Ok(())
}

/// 加载时锁定文件并流式校验所有候选库。
fn checked_runtime(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > 64 << 20 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    if cfg!(all(windows, target_arch = "x86_64")) {
        let mut hash = digest_io::IoWrapper(Sha256::new());
        std::io::copy(&mut &file, &mut hash)?;
        if hex::encode(hash.0.finalize()) != DLL_HASH {
            return Err(std::io::Error::other("ONNX Runtime DLL 校验失败"));
        }
    }
    Ok(file)
}

/// 验证查找顺序和错误摘要拒绝。
#[test]
fn discovery_and_integrity() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("app.exe");
    let cache = dir.path().join("cached.dll");
    let custom = dir.path().join("custom.dll");
    assert_eq!(discover(None, &cache, &exe), None);
    for p in [exe.with_file_name(DLL), cache.clone(), custom.clone()] {
        fs::write(&p, b"fixture").unwrap();
        assert_eq!(discover(Some(custom.clone()), &cache, &exe), Some(p));
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    assert!(checked_runtime(&cache).is_err());
    assert!(verified_archive(&b"short"[..]).is_err());
    assert!(verify(b"tampered", DLL_HASH).is_err());
    verify(b"abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").unwrap();
}

/// 可选真实库验证，并发调用必须复用同一环境。
#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn concurrent_runtime() {
    let Some(path) = env::var_os("LITBOARD_TEST_ORT_DLL") else { return };
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("onnxruntime");
    fs::create_dir(&cache).unwrap();
    fs::copy(path, cache.join(DLL)).unwrap();
    let model = dir.path().join("paddle");
    std::thread::scope(|scope| {
        for _ in 0..8 { scope.spawn(|| initialize(&model).unwrap()); }
    });
    assert!(ort::session::Session::builder().is_ok());
}
