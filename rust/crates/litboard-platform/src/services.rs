//! 平台层错误、对话框、剪贴板与更新入口契约。

use std::fmt;

/// 平台层统一错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformError {
    /// 目标链接不在安全协议白名单内。
    UnsafeUrl(String),
    /// 本地文件系统或 IPC 错误。
    Io(String),
    /// 凭据存取错误。
    Credential(String),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsafeUrl(url) => write!(f, "blocked unsafe external url: {url}"),
            Self::Io(msg) => write!(f, "platform io error: {msg}"),
            Self::Credential(msg) => write!(f, "credential store error: {msg}"),
        }
    }
}

impl std::error::Error for PlatformError {}

/// 原生文件对话框请求描述符（由组合根桥接到 CPUI FileDialog）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogRequest {
    /// 选择待导入的文献或附件文件。
    OpenPapers,
    /// 选择本地数据或导入目录。
    PickFolder,
    /// 导出备份或引用文件。
    SaveExport {
        /// 建议默认文件名。
        default_name: String,
    },
}

/// 剪贴板写入请求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardAction {
    /// 复制纯文本到系统剪贴板。
    CopyText(String),
}

/// 应用更新检查状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    /// 尚未检查。
    Idle,
    /// 正在检查更新。
    Checking,
    /// 已是最新版本。
    UpToDate {
        /// 当前版本号。
        current_version: String,
    },
    /// 发现可用更新。
    Available {
        /// 新版本号。
        version: String,
        /// 发布页安全链接。
        release_url: String,
    },
    /// 更新检查失败。
    Error(String),
}

/// 更新检查服务抽象（阶段 5 接入真实 Release 获取器）。
pub trait UpdateService: Send + Sync {
    /// 查询当前应用版本状态。
    fn check_now(&self, current_version: &str) -> UpdateStatus;
}

/// 阶段 1 默认离线更新桩，保持确定性行为。
#[derive(Debug, Default, Clone, Copy)]
pub struct OfflineUpdateService;

impl UpdateService for OfflineUpdateService {
    fn check_now(&self, current_version: &str) -> UpdateStatus {
        UpdateStatus::UpToDate { current_version: current_version.to_owned() }
    }
}
