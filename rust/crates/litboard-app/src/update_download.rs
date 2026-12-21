//! 逐跳验证 GitHub 发布附件，校验后原子发布。
#![forbid(unsafe_code)]
use super::guarded_http::{client, target};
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

/// 匹配当前版本的官方安装包或便携包。
pub(super) fn select_asset(release: &Value) -> Option<ReleaseAsset> {
    let tag = release["tag_name"].as_str()?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    if release["draft"] == true || release["prerelease"] == true || version.split('.').count() != 3
        || !version.split('.').all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())) { return None; }
    let assets = release["assets"].as_array()?;
    let root = format!("{ROOT}/{tag}");
    let sums = if assets.iter().any(|a| a["name"] == "SHA256SUMS") { "SHA256SUMS" } else { "SHA256SUMS.txt" };
    for kind in ["Setup", "Portable"] {
        let name = format!("LitBoard-{kind}-{version}-x64.exe");
        let url = format!("{root}/{name}");
        if let Some(a) = assets.iter().find(|a| a["name"] == name && a["browser_download_url"] == url
            && (a["state"].is_null() || a["state"] == "uploaded")) {
            let digest = if a["digest"].is_null() { None } else { Some(a["digest"].as_str()?.to_owned()) };
            return Some(ReleaseAsset { name, url, digest, sums_url: format!("{root}/{sums}") });
        }
    }
    None
}

/// 在每个重定向前校验 HTTPS、域名及本机例外。
fn get(url: &str, local: bool) -> Result<ureq::Response, String> {
    let agent = client(local, 300);
    let mut next = url.to_owned();
    for hop in 0..=4 {
        let parsed = target(&next, local)?;
        let host = parsed.host.as_str();
        if !local && (!matches!(parsed.port, None | Some(443)) || !matches!(host,
            "github.com" | "release-assets.githubusercontent.com" | "objects.githubusercontent.com")
            || (hop == 0 && !next.starts_with(&format!("{ROOT}/")))) {
            return Err("更新地址不属于官方发布源".into());
        }
        let resp = agent.get(&next).call().map_err(|e| match e {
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
fn expected_hash(asset: &ReleaseAsset, local: bool) -> Result<String, String> {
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
    if bytes == 0 || format!("{:x}", hash.finalize()) != expected { return Err("SHA-256 校验失败".into()); }
    file.sync_all().map_err(|e| e.to_string())
}

/// 下载校验通过后返回就绪路径，绝不执行文件。
pub fn download_verified_update(asset: &ReleaseAsset, dir: &Path, policy: UrlPolicy, cancel: &CancelToken) -> Result<PathBuf, String> {
    let local = policy == UrlPolicy::HttpsOrLocalhost;
    if asset.name.len() > 180 || !asset.name.starts_with("LitBoard-") || !asset.name.ends_with(".exe")
        || !asset.name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || !asset.url.ends_with(&format!("/{}", asset.name)) { return Err("不安全的更新文件名".into()); }
    if !local {
        let path = asset.url.strip_prefix(&format!("{ROOT}/")).ok_or("更新来源无效")?;
        let (tag, name) = path.split_once('/').ok_or("更新路径无效")?;
        if name != asset.name || tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_digit() || b".v".contains(&b))
            || !tag.bytes().any(|b| b.is_ascii_digit()) { return Err("更新路径无效".into()); }
        if asset.digest.is_none() && !["SHA256SUMS", "SHA256SUMS.txt"].iter()
            .any(|name| asset.sums_url == format!("{ROOT}/{tag}/{name}")) { return Err("校验清单来源无效".into()); }
    }
    target(&asset.url, local)?;
    cancel.check().map_err(|e| e.to_string())?;
    let expected = expected_hash(asset, local)?;
    let resp = get(&asset.url, local)?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let ready = dir.join(&asset.name);
    let stage = dir.join(format!(".{}.{}.part", asset.name, super::next_stage_id()));
    let file = File::create_new(&stage).map_err(|e| e.to_string())?;
    let result = verify_stream(resp.into_reader(), file, &expected, cancel)
        .and_then(|_| fs::rename(&stage, &ready).map_err(|e| e.to_string()));
    if result.is_err() { let _ = fs::remove_file(stage); }
    result.map(|_| ready)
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
