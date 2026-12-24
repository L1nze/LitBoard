//! 逐跳验证 GitHub 发布附件，校验后原子发布。
#![forbid(unsafe_code)]
use super::guarded_http::{client, target};
use super::identity::{packages, stable_version, candidates};
use litboard_net::{CancelToken, UrlPolicy, resolve_redirect};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const ROOT: &str = "https://github.com/L1nze/LitBoard/releases/download";
const LIMIT: u64 = 1024 * 1024 * 1024;

/// 已识别的发行附件与校验信息。
#[derive(Clone)]
pub struct ReleaseAsset {
    /// 本地文件名。
    pub name: String,
    /// 发行附件地址。
    pub url: String,
    /// GitHub 提供的带算法前缀摘要。
    pub digest: Option<String>,
    /// 无独立摘要时使用的校验清单。
    pub sums_url: String,
}

impl ReleaseAsset {
    /// 从 GitHub 发布信息选取受信任的附件。
    pub fn from_release(release: &Value) -> Option<Self> {
        select_asset(release)
    }
}

/// 检查官方路径与版本绑定。
impl ReleaseAsset {
    /// 拒绝不同版本和非法下载来源。
    pub(super) fn official_tag(&self) -> Result<&str, String> {
        let path = self.url.strip_prefix(&format!("{ROOT}/")).ok_or("更新来源无效")?;
        let (tag, name) = path.split_once('/').ok_or("更新路径无效")?;
        let version = stable_version(tag).ok_or("更新版本无效")?;
        if name != self.name || !packages(version).contains(&self.name) { return Err("更新路径无效".into()); }
        if self.digest.is_none() && !["SHA256SUMS", "SHA256SUMS.txt"].iter()
            .any(|name| self.sums_url == format!("{ROOT}/{tag}/{name}")) { return Err("校验清单来源无效".into()); }
        Ok(tag)
    }
}

/// 限定已上传的官方同版本附件。
fn uploaded(a: &Value, root: &str, name: &str) -> bool {
    a["name"] == name && a["browser_download_url"] == format!("{root}/{name}")
        && (a["state"].is_null() || a["state"] == "uploaded")
}

/// 匹配当前版本的官方安装包或便携包。
pub(super) fn select_asset(release: &Value) -> Option<ReleaseAsset> {
    select_for(release, None)
}

/// 按当前形态过滤正式附件。
pub(super) fn select_for(release: &Value, portable: Option<bool>) -> Option<ReleaseAsset> {
    let tag = release["tag_name"].as_str()?;
    let version = stable_version(tag)?;
    if release["draft"] == true || release["prerelease"] == true { return None; }
    let assets = release["assets"].as_array()?;
    let root = format!("{ROOT}/{tag}");
    let sums = if assets.iter().any(|a| uploaded(a, &root, "SHA256SUMS.txt")) {
        "SHA256SUMS.txt"
    } else {
        "SHA256SUMS"
    };
    for name in candidates(version, portable) {
        let url = format!("{root}/{name}");
        if let Some(a) = assets.iter().find(|a| uploaded(a, &root, &name)) {
            let digest = if a["digest"].is_null() { None } else { Some(a["digest"].as_str()?.to_owned()) };
            return Some(ReleaseAsset { name, url, digest, sums_url: format!("{root}/{sums}") });
        }
    }
    None
}

/// 在每个重定向前校验 HTTPS、域名及本机例外。
fn get(url: &str, local: bool) -> Result<ureq::Response, String> {
    let mut next = url.to_owned();
    for hop in 0..=4 {
        let parsed = target(&next, local)?;
        let host = parsed.host.as_str();
        if !local && (!matches!(parsed.port, None | Some(443)) || !matches!(host,
            "github.com" | "release-assets.githubusercontent.com" | "objects.githubusercontent.com")
            || (hop == 0 && !next.starts_with(&format!("{ROOT}/")))) {
            return Err("更新地址不属于官方发布源".into());
        }
        let request = if local { client(true, 300).get(&next) } else { litboard_net::builtin_request("GET", &next, 300)? };
        let resp = request.call().map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("下载失败 HTTP {code}"),
            ureq::Error::Transport(t) => format!("下载连接失败：{}", t.kind()),
        })?;
        match resp.status() {
            200 => return Ok(resp),
            301 | 302 | 303 | 307 | 308 if !local => {
                next = resolve_redirect(&parsed, resp.header("Location").ok_or("缺少重定向地址")?).map_err(|e| e.to_string())?;
            }
            status => return Err(format!("更新服务 HTTP {status}")),
        }
    }
    Err("更新重定向过多".into())
}

/// 严格匹配唯一文件名和完整 SHA-256。
pub(super) fn expected_hash(asset: &ReleaseAsset, local: bool) -> Result<String, String> {
    let hash = if let Some(digest) = &asset.digest {
        digest.strip_prefix("sha256:").ok_or("更新摘要算法错误")?.to_owned()
    } else {
        let mut text = String::new();
        get(&asset.sums_url, local)?.into_reader().take(1_048_577).read_to_string(&mut text).map_err(|e| e.to_string())?;
        if text.len() > 1_048_576 { return Err("校验清单过大".into()); }
        let mut entries = text.lines().filter_map(|line| line.trim().split_once(char::is_whitespace))
            .filter(|(_, name)| name.trim_start().trim_start_matches('*') == asset.name);
        let hash = entries.next().ok_or("校验清单缺少对应附件")?.0;
        if entries.next().is_some() { return Err("校验清单附件重复".into()); }
        hash.to_owned()
    };
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("无效 SHA-256".into()); }
    Ok(hash.to_ascii_lowercase())
}

/// 边读边校验，限制包大小并刷新磁盘。
fn verify_stream(mut src: impl Read, mut file: File, expected: &str, cancel: &CancelToken) -> Result<(), String> {
    let mut hash = Sha256::new();
    let mut bytes = 0;
    let mut buf = [0; 65536];
    loop {
        cancel.check().map_err(|e| e.to_string())?;
        let n = src.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        bytes += n as u64;
        if bytes > LIMIT { return Err("更新包过大".into()); }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        hash.update(&buf[..n]);
    }
    if bytes == 0 || hex::encode(hash.finalize()) != expected { return Err("SHA-256 校验失败".into()); }
    file.sync_all().map_err(|e| e.to_string())
}

/// 下载校验通过后返回就绪路径，绝不执行文件。
pub fn download_verified_update(asset: &ReleaseAsset, dir: &Path, policy: UrlPolicy, cancel: &CancelToken) -> Result<PathBuf, String> {
    download_receipt(asset, dir, policy, cancel).map(|r| r.path)
}

/// 仅由完整校验生成的下载记录。
#[derive(Debug, Clone)]
pub struct Receipt {
    pub(super) path: PathBuf,
    pub(super) expected: String,
    pub(crate) tag: String,
    pub(crate) trusted: bool,
}

impl Receipt {
    /// 返回已下载的路径。
    pub fn path(&self) -> &Path { &self.path }

    /// 获取已验证文件名。
    pub(super) fn name(&self) -> &str { self.path.file_name().and_then(|s| s.to_str()).unwrap_or("") }

    /// 判断是否只需定位文件。
    pub(crate) fn portable(&self) -> bool { self.name().starts_with("LitBoard-Portable-") }

    /// 比对当前发布与同版本缓存。
    pub(crate) fn matches(&self, asset: &ReleaseAsset) -> bool {
        self.name() == asset.name && asset.official_tag().ok() == Some(&self.tag)
    }

    /// 重开后仅允许已核对官方摘要的包。
    pub(crate) fn prepare(&self) -> Result<File, String> {
        if !self.trusted { return Err("请联网检查更新并核对官方摘要".into()); }
        self.checked_file()
    }

    /// 创建测试回执。
    #[cfg(test)]
    pub(crate) fn test_receipt(path: PathBuf) -> Self {
        Self { path, expected: hex::encode(Sha256::digest(b"update")), tag: "v2.1.0".into(), trusted: true }
    }

    /// 限定发行包并重新校验磁盘内容。
    pub(super) fn checked_file(&self) -> Result<File, String> {
        let meta = self.path.symlink_metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > LIMIT || !self.path.is_absolute() {
            return Err("安装路径无效".into());
        }
        let version = stable_version(&self.tag).ok_or("更新版本无效")?;
        if !packages(version).iter().any(|name| name == self.name()) {
            return Err("更新文件名无效".into());
        }
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
        let mut file = options.open(&self.path).map_err(|e| e.to_string())?;
        let mut hash = digest_io::IoWrapper(Sha256::new());
        std::io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
        if hex::encode(hash.0.finalize()) != self.expected { return Err("安装包已被修改".into()); }
        Ok(file)
    }
}

/// 验证安装入口拒绝空回执和便携包。
#[cfg(test)]
fn launch_verified_installer(receipt: Option<&Receipt>) -> Result<File, String> {
    let receipt = receipt.ok_or("尚未验证安装包")?;
    if receipt.portable() { return Err("仅支持启动安装包".into()); }
    receipt.prepare()
}

/// 校验后保留来源摘要。
pub(crate) fn download_receipt(asset: &ReleaseAsset, dir: &Path, policy: UrlPolicy, cancel: &CancelToken) -> Result<Receipt, String> {
    let local = policy == UrlPolicy::HttpsOrLocalhost;
    if asset.name.len() > 180 || !asset.name.starts_with("LitBoard-") || !asset.name.ends_with(".exe")
        || !asset.name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || !asset.url.ends_with(&format!("/{}", asset.name)) { return Err("不安全的更新文件名".into()); }
    let tag = if local { String::new() } else { asset.official_tag()?.to_owned() };
    target(&asset.url, local)?;
    cancel.check().map_err(|e| e.to_string())?;
    let expected = expected_hash(asset, local)?;
    let resp = get(&asset.url, local)?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let ready = dir.canonicalize().map_err(|e| e.to_string())?.join(&asset.name);
    let stage = dir.join(format!(".{}.{}.part", asset.name, super::next_stage_id()));
    let file = File::create_new(&stage).map_err(|e| e.to_string())?;
    let result = verify_stream(resp.into_reader(), file, &expected, cancel)
        .and_then(|_| fs::rename(&stage, &ready).map_err(|e| e.to_string()));
    if result.is_err() { let _ = fs::remove_file(stage); }
    result.map(|_| Receipt { path: ready, expected, tag, trusted: !local })
}

/// 验证发布元数据与官方附件路径严格绑定。
#[cfg(test)]
#[test]
fn metadata_requires_official_versioned_package() {
    let tag = "v1.2.3";
    let name = "LitBoard-Setup-1.2.3-x64.exe";
    let digest = format!("sha256:{}", "a".repeat(64));
    let mut release = serde_json::json!({"tag_name":tag, "assets":[{
        "name":name,"digest":digest,"browser_download_url":format!("{ROOT}/{tag}/{name}"),"state":"uploaded"
    }]});
    let mut asset = select_asset(&release).unwrap();
    assert_eq!(expected_hash(&asset, false).unwrap(), "a".repeat(64));
    asset.digest = Some("sha256:abcd".into());
    assert!(expected_hash(&asset, false).is_err());
    release["assets"][0]["browser_download_url"] = "https://127.0.0.1/file.exe".into();
    assert!(select_asset(&release).is_none());
}

/// 拒绝非正式版本与非官方校验文件。
#[test]
fn reject_invalid_tags_and_manifest_urls() {
    for tag in ["v1.0", "v01.2.3", "1.2.3-rc", "vv1.2.3", "1..3", "1.2.3/4"] {
        assert!(stable_version(tag).is_none());
    }
    let name = "LitBoard-Setup-2.0.0-x64.exe";
    let mut release = serde_json::json!({"tag_name":"2.0.0","assets":[
        {"name":name,"browser_download_url":format!("{ROOT}/2.0.0/{name}")},
        {"name":"SHA256SUMS.txt","browser_download_url":"https://example.org/wrong"}
    ]});
    assert_eq!(select_asset(&release).unwrap().sums_url, format!("{ROOT}/2.0.0/SHA256SUMS"));
    release["assets"][0]["state"] = "new".into();
    assert!(select_asset(&release).is_none());
}

/// 不执行安装包，验证缺失与篡改拒绝。
#[test]
fn installer_guard() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("LitBoard-Rust-Setup.exe");
    let receipt = Receipt { path: path.clone(), expected: hex::encode(Sha256::digest(b"good")), tag: "v2.1.0".into(), trusted: true };
    assert!(launch_verified_installer(None).is_err());
    assert!(receipt.checked_file().is_err());
    fs::write(&path, b"good").unwrap();
    assert!(receipt.checked_file().is_ok());
    fs::write(path, b"evil").unwrap();
    assert!(receipt.checked_file().is_err());
}
