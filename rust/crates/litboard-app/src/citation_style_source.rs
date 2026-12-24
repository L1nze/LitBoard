//! 从本地文件、内置资源或显式请求的官方样式库读取 CSL。

use crate::cred_vault::atomic_write_bytes;
use litboard_citation::{CslStyle, parse_csl_xml, preset_csl_style};
use litboard_net::{UrlPolicy, validate_url};
use litboard_ui::WordStyleOption;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const OFFICIAL_SOURCE: &str = "https://raw.githubusercontent.com/citation-style-language/styles/master";
const MAX_STYLE_BYTES: u64 = 512 * 1024;

pub(crate) struct CslSource {
    config_dir: Option<PathBuf>,
    test_source: Option<(String, UrlPolicy)>,
}

pub(crate) struct StyleSelection {
    pub(crate) key: String,
    pub(super) path: String,
    pub(crate) style: CslStyle,
}

impl StyleSelection {
    /// 生成内置样式选择。
    pub(super) fn builtin(option: WordStyleOption) -> Self {
        Self { key: option.id().into(), path: String::new(), style: preset_csl_style(option.id()) }
    }

    /// 为已有词典或视图返回所选格式。
    pub(super) fn option(&self) -> WordStyleOption {
        WordStyleOption::from_id(&self.key).unwrap_or(WordStyleOption::CustomCsl)
    }
}

impl CslSource {
    /// 初始化离线样式来源。
    pub(super) fn new(config_dir: Option<PathBuf>) -> Self {
        Self { config_dir, test_source: None }
    }

    /// 绑定当前配置和样式缓存目录。
    pub(super) fn set_config_dir(&mut self, dir: PathBuf) { self.config_dir = Some(dir); }

    /// 允许测试显式使用回环样式服务器。
    pub(super) fn set_test_source(&mut self, base_url: String, policy: UrlPolicy) {
        self.test_source = Some((base_url, policy));
    }

    /// 恢复选择时只访问已有本地样式。
    pub(crate) fn load(&self, key: &str) -> Result<StyleSelection, String> {
        if let Some(option) = WordStyleOption::from_id(key) {
            return Ok(StyleSelection::builtin(option));
        }
        let path = if let Some(id) = key.strip_prefix("online:") {
            self.cache_path("csl-styles", &style_id(id)?)?
        } else if let Some(hash) = key.strip_prefix("local:") {
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("无效的本地 CSL 样式标识".into());
            }
            self.cache_path("csl-local-styles", hash)?
        } else if let Some(path) = key.strip_prefix("custom:") {
            PathBuf::from(path)
        } else {
            return Err("未找到所选的 CSL 样式".into());
        };
        let style = read_style(&path)?;
        Ok(selection(key.into(), &path, style))
    }

    /// 导入并缓存用户选中的独立 CSL。
    pub(crate) fn import(&self, path: &Path) -> Result<StyleSelection, String> {
        let xml = read_local(path)?;
        let style = parse_csl_xml(&xml)?;
        let (key, cache) = if self.config_dir.is_some() {
            let hash = hex::encode(Sha256::digest(xml.as_bytes()));
            let cache = self.cache_path("csl-local-styles", &hash)?;
            atomic_write_bytes(&cache, xml.as_bytes())?;
            (format!("local:{hash}"), cache)
        } else {
            (format!("custom:{}", path.display()), path.to_owned())
        };
        Ok(selection(key, &cache, style))
    }

    /// 在用户请求后复用缓存或下载样式。
    pub(crate) fn fetch(&self, raw_id: &str) -> Result<StyleSelection, String> {
        let id = style_id(raw_id)?;
        let key = format!("online:{id}");
        let path = self.cache_path("csl-styles", &id)?;
        if let Ok(style) = read_style(&path) {
            return Ok(selection(key, &path, style));
        }
        let (url, policy) = self.test_source.as_ref().map_or_else(
            || (format!("{OFFICIAL_SOURCE}/{id}.csl"), UrlPolicy::PublicHttpsOnly),
            |(base, policy)| (format!("{}/{id}", base.trim_end_matches('/')), *policy),
        );
        let parsed = validate_url(&url, policy).map_err(|e| format!("CSL 地址安全校验未通过：{e}"))?;
        if self.test_source.is_some() && parsed.host != "127.0.0.1" {
            return Err("CSL 测试地址安全校验未通过".into());
        }
        let xml = fetch_style(&url)?;
        let style = parse_csl_xml(&xml)?;
        atomic_write_bytes(&path, xml.as_bytes())?;
        Ok(selection(key, &path, style))
    }

    /// 计算由可信目录和已校验键组成的缓存路径。
    fn cache_path(&self, folder: &str, id: &str) -> Result<PathBuf, String> {
        let config = self.config_dir.as_ref().ok_or("CSL 样式缓存目录未配置")?;
        Ok(config.join(folder).join(format!("{id}.csl")))
    }
}

/// 保存解析结果和缓存位置。
fn selection(key: String, path: &Path, style: CslStyle) -> StyleSelection {
    StyleSelection { key, path: path.to_string_lossy().into_owned(), style }
}

/// 将输入限定为样式库单个文件名。
fn style_id(raw: &str) -> Result<String, String> {
    let id = raw.trim().trim_end_matches(".csl");
    if id.is_empty() || id.len() > 100 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return Err("无效的 CSL 样式 ID（仅允许字母、数字、短横线与下划线）".into());
    }
    Ok(id.to_owned())
}

/// 只读取本机绝对路径中的普通文件。
fn read_local(path: &Path) -> Result<String, String> {
    ensure_local(path)?;
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    ensure_local(&path)?;
    if !path.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("请选择本地 CSL 样式文件".into());
    }
    read_xml(File::open(path).map_err(|e| e.to_string())?)
}

/// 拒绝共享路径和设备路径。
fn ensure_local(path: &Path) -> Result<(), String> {
    use std::path::{Component, Prefix};
    let local = match path.components().next() {
        Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => true,
    };
    if !local || !path.is_absolute() {
        return Err("请选择本机绝对路径中的 CSL 文件".into());
    }
    Ok(())
}

/// 从上限内的缓冲区解码 UTF-8。
fn read_xml(reader: impl Read) -> Result<String, String> {
    let mut data = Vec::new();
    reader.take(MAX_STYLE_BYTES + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_STYLE_BYTES {
        return Err("CSL 样式超过 512 KiB".into());
    }
    String::from_utf8(data).map_err(|e| format!("CSL 样式需为 UTF-8：{e}"))
}

/// 读取并验证缓存或旧版导入文件。
fn read_style(path: &Path) -> Result<CslStyle, String> { parse_csl_xml(&read_local(path)?) }

/// 限制下载大小和重定向。
fn fetch_style(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(12)).build();
    let response = agent.get(url).set("Accept", "application/xml, text/xml, */*").call()
        .map_err(|e| format!("拉取在线 CSL 样式失败：{e}"))?;
    if response.status() != 200 {
        return Err(format!("无法获取 CSL 样式，HTTP {}", response.status()));
    }
    read_xml(response.into_reader())
}
