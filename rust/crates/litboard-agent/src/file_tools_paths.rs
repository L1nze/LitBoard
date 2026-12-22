//! 解析本机路径，校验文件名和链接，并识别敏感目标。

use super::{FileToolRoots, invalid};
use crate::AgentError;
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

pub(super) struct Target {
    pub path: PathBuf,
    pub metadata: Option<Metadata>,
    hidden: bool,
}

impl FileToolRoots {
    /// 解析绝对路径、桌面别名和文档相对路径。
    pub(super) fn resolve(&self, raw: &str) -> Result<PathBuf, AgentError> {
        let raw = raw.replace('\\', "/");
        if raw.is_empty() || raw.len() > 32760 || raw.starts_with("//") {
            return Err(invalid("请提供有效的本机路径"));
        }
        let path = Path::new(&raw);
        if path.is_absolute() {
            return Ok(path.to_owned());
        }
        if path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))) {
            return Err(invalid("请提供完整的本机路径"));
        }
        let (head, tail) = raw.split_once('/').unwrap_or((&raw, ""));
        let (desktop, relative) = match head.to_ascii_lowercase().as_str() {
            "desktop" | "桌面" => (true, tail),
            "documents" | "document" | "文档" | "我的文档" | "我的文件" => (false, tail),
            _ => (false, raw.as_str()),
        };
        if Path::new(relative).has_root() {
            return Err(invalid("目录别名后的路径必须是相对路径"));
        }
        let root = if desktop { &self.desktop } else { &self.documents };
        let root = root.clone().map_or_else(|| system_folder(desktop), Ok)?;
        Ok(root.join(relative))
    }

    /// 检查真实目标和宿主管理目录。
    pub(super) fn sensitive(&self, target: &Target) -> bool {
        self.sensitive_path(&target.path, target.hidden)
    }

    /// 检查目录遍历中的候选路径。
    pub(super) fn sensitive_path(&self, path: &Path, hidden: bool) -> bool {
        hidden || path.iter().filter_map(|name| name.to_str()).any(sensitive_name)
            || self.protected.iter().any(|root| within(path, root))
    }

    /// 避免审批范围扩大到其他受保护目录。
    pub(super) fn can_descend(&self, path: &Path, approved_root: &Path) -> bool {
        self.protected.iter().all(|root| !within(path, root) || within(approved_root, root))
    }
}

impl Target {
    /// 检查每段路径并拒绝链接与特殊文件。
    pub fn inspect(path: &Path) -> Result<Self, AgentError> {
        validate_path(path)?;
        let mut walked = PathBuf::new();
        let mut metadata = None;
        let mut hidden = false;
        for part in path.components() {
            walked.push(part);
            if matches!(part, Component::Prefix(_)) { continue; }
            metadata = match fs::symlink_metadata(&walked) {
                Ok(meta) if safe_type(&meta) => Some(meta),
                Ok(_) => return Err(invalid("文件路径包含链接、重解析点或特殊文件")),
                Err(err) if err.kind() == ErrorKind::NotFound => None,
                Err(err) => return Err(err.into()),
            };
            hidden |= metadata.as_ref().is_some_and(is_hidden)
                && matches!(part, Component::Normal(_)) && !temp_ancestor(&walked);
        }
        let actual = if metadata.is_some() {
            fs::canonicalize(&walked)?
        } else {
            let parent = walked.parent().ok_or_else(|| invalid("缺少文件的上级目录"))?;
            let leaf = walked.file_name().ok_or_else(|| invalid("缺少文件名"))?;
            fs::canonicalize(parent)?.join(leaf)
        };
        if !within(&actual, &walked) || !within(&walked, &actual) {
            return Err(invalid("解析后的文件路径已变更"));
        }
        Ok(Self { path: actual, metadata, hidden })
    }

    /// 判断目标是否已经存在。
    pub fn exists(&self) -> bool { self.metadata.is_some() }

    /// 判断目标是否为目录。
    pub fn directory(&self) -> bool { self.metadata.as_ref().is_some_and(Metadata::is_dir) }

    /// 返回目标文件名。
    pub fn name(&self) -> &str { self.path.file_name().and_then(|s| s.to_str()).unwrap_or("") }
}

/// 拒绝设备路径、越级路径和非法名称。
fn validate_path(path: &Path) -> Result<(), AgentError> {
    use std::path::Prefix;
    if !path.is_absolute() {
        return Err(invalid("本机路径必须是绝对路径"));
    }
    for part in path.components() {
        let valid = match part {
            Component::Prefix(prefix) => matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
            Component::Normal(name) => name.to_str().is_some_and(valid_name),
            Component::RootDir => true,
            Component::CurDir | Component::ParentDir => false,
        };
        if !valid { return Err(invalid("文件路径包含无效名称")); }
    }
    Ok(())
}

/// 校验单个跨平台本地文件名。
pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.encode_utf16().count() <= 255 && !name.ends_with([' ', '.'])
        && !name.chars().any(|c| c.is_control() || matches!(c,
            '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*'
            | '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        && !reserved_device(name)
}

/// 识别 Windows 保留设备名。
fn reserved_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || ["com", "lpt"].iter().any(|p| stem.strip_prefix(p).is_some_and(|n| {
            matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        }))
}

/// 判断目标类型是否允许读写。
pub(super) fn safe_type(meta: &Metadata) -> bool {
    !meta.file_type().is_symlink() && (meta.is_dir() || meta.is_file()) && !reparse_point(meta)
}

/// 识别 Windows 重解析点。
#[cfg(windows)]
fn reparse_point(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

/// 非 Windows 无重解析点属性。
#[cfg(not(windows))]
fn reparse_point(_: &Metadata) -> bool { false }

/// 读取 Windows 隐藏属性。
#[cfg(windows)]
pub(super) fn is_hidden(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x2 != 0
}

/// 非 Windows 以名称判断隐藏。
#[cfg(not(windows))]
pub(super) fn is_hidden(_: &Metadata) -> bool { false }

/// 系统临时目录不继承上级隐藏属性。
#[cfg(windows)]
fn temp_ancestor(path: &Path) -> bool {
    let temp = std::env::temp_dir();
    within(&temp, path) && !within(path, &temp)
}

/// 非 Windows 无需排除隐藏属性。
#[cfg(not(windows))]
fn temp_ancestor(_: &Path) -> bool { false }

/// 识别凭证、密钥和点文件。
pub(super) fn sensitive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".", "credential", "secret", "id_rsa", "id_ed25519", "id_dsa", "id_ecdsa"]
        .iter().any(|prefix| lower.starts_with(prefix))
        || [".pem", ".key", ".pfx", ".p12"].iter().any(|ext| lower.ends_with(ext))
}

/// 判断扩展名是否为普通文档。
pub(super) fn document(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
        matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "txt" | "csv" | "tsv" | "bib" | "ris")
    })
}

/// 判断路径是否在已归一化的目录下。
fn within(path: &Path, root: &Path) -> bool {
    if cfg!(windows) {
        let plain = |p: &Path| display_path(p).to_lowercase();
        Path::new(&plain(path)).starts_with(plain(root))
    } else {
        path.starts_with(root)
    }
}

/// 保护会话存档及附件目录。
pub(super) fn protected_session_file(root: &Path, path: &Path) -> Result<bool, AgentError> {
    let root = match Target::inspect(root) {
        Ok(root) if root.exists() => root.path,
        Ok(_) => return Ok(false),
        Err(err) => return Err(err),
    };
    Ok(within(path, &root) && path.iter().skip(root.iter().count())
        .filter_map(|part| part.to_str()).any(reserved_session_name))
}

/// 识别会话存储独占的名称。
pub(super) fn reserved_session_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "session.json" || lower.starts_with("session.json.")
        || lower == "会话记录.md" || lower.starts_with("会话记录.md.")
        || lower == "附件" || lower.starts_with('.')
}

/// 隐去 Windows 扩展路径前缀。
pub(super) fn display_path(path: &Path) -> String {
    let shown = path.to_string_lossy();
    shown.strip_prefix(r"\\?\").unwrap_or(&shown).into()
}

/// 查询 Windows 的重定向桌面或文档目录。
#[cfg(windows)]
fn system_folder(desktop: bool) -> Result<PathBuf, AgentError> {
    use std::os::windows::process::CommandExt;
    let folder = if desktop { "DesktopDirectory" } else { "MyDocuments" };
    let script = format!("[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);[Environment]::GetFolderPath('{folder}','DoNotVerify')");
    let output = std::process::Command::new("powershell.exe").creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", &script]).output()?;
    let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim_end());
    if output.status.success() && path.is_absolute() { return Ok(path); }
    Err(invalid("无法定位系统目录，请使用绝对路径"))
}

/// 读取当前账号的桌面或文档目录。
#[cfg(not(windows))]
fn system_folder(desktop: bool) -> Result<PathBuf, AgentError> {
    let home = std::env::var_os("HOME").map(PathBuf::from)
        .filter(|p| p.is_absolute()).ok_or_else(|| invalid("无法定位用户目录"))?;
    Ok(home.join(if desktop { "Desktop" } else { "Documents" }))
}
