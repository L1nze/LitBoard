//! 读写当前库专用的本机工作区记录，限制数据大小和路径。

use super::snapshot::WindowWorkspaceSnapshot;
use crate::auto_fulltext::managed_path::{local_absolute, open_managed};
use crate::cred_vault::atomic_write_bytes;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "workspace-session.json";
const VERSION: u8 = 2;
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_WINDOWS: usize = 128;

/// 正常退出时保存的本机工作区清单。
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredWorkspace {
    version: u8,
    library: String,
    focused: usize,
    windows: Vec<WindowWorkspaceSnapshot>,
}

/// 按实际库目录定位专用会话文件。
pub(super) struct WorkspaceFile { root: PathBuf, key: String }

impl WorkspaceFile {
    /// 绑定规范化后的当前文献库目录。
    pub(super) fn new(root: &Path) -> Option<Self> {
        let root = root.canonicalize().ok()?;
        if !local_absolute(&root) { return None; }
        let digest = Sha256::digest(root.as_os_str().as_encoded_bytes());
        let key = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        Some(Self { root, key })
    }

    /// 读取有界工作区记录，版本或内容异常则回退。
    pub(super) fn load(&self) -> Option<(usize, Vec<WindowWorkspaceSnapshot>)> {
        let file = open_managed(&self.root.join(FILE_NAME), &self.root)?;
        let mut raw = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut raw).ok()?;
        if raw.len() as u64 > MAX_BYTES { return None; }
        let mut session: StoredWorkspace = serde_json::from_slice(&raw).ok()?;
        if !matches!(session.version, 1 | VERSION) || session.library != self.key || session.windows.len() > MAX_WINDOWS
            || session.focused >= session.windows.len() { return None; }
        if session.version == 1 { session.windows.first_mut()?.clear_legacy_default_pin(); }
        Some((session.focused, session.windows))
    }

    /// 原子冲刷窗口列表，写入失败保留旧记录。
    pub(super) fn save(&self, focused: usize, windows: Vec<WindowWorkspaceSnapshot>) -> Result<(), String> {
        let session = StoredWorkspace { version: VERSION, library: self.key.clone(), focused, windows };
        let data = serde_json::to_vec(&session).map_err(|err| err.to_string())?;
        if data.len() as u64 > MAX_BYTES || session.windows.len() > MAX_WINDOWS {
            return Err("工作区记录超过保存上限".into());
        }
        atomic_write_bytes(&self.root.join(FILE_NAME), &data)
    }
}
