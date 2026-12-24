//! 每个文献库独占一条次实例消息队列，搬移成功后连同库锁一起切换。

use super::SharedWaker;
use crate::data_bootstrap::StartupDataPaths;
use litboard_platform::{AcquireOutcome, SecondInstanceMessage, SingleInstanceGuard, acquire_or_forward};
use litboard_platform::single_instance::reserve_instance;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

struct Lease {
    directory: PathBuf,
    _guard: SingleInstanceGuard,
}

/// 桌面库锁及对应的唤醒与次实例接收端。
pub struct DesktopInstance {
    pub(super) messages: mpsc::Receiver<SecondInstanceMessage>,
    pub(super) waker: SharedWaker,
    lease: Option<Lease>,
}

impl DesktopInstance {
    /// 启动和搬移按同一个规范路径计算库身份。
    pub fn domain(paths: Option<&StartupDataPaths>) -> Result<String, String> {
        let Some(paths) = paths else { return Ok("demo".into()) };
        litboard_db::validate_research_directory(&paths.config_dir).map_err(|e| e.to_string())?;
        library_domain(&paths.library_dir)
    }

    /// 启动前取得守卫，已转交时不再打开数据库。
    pub fn start(directory: PathBuf, args: &[String]) -> Result<Option<Self>, String> {
        let (tx, rx) = mpsc::channel();
        let waker = Arc::new(Mutex::new(None));
        let result = acquire_or_forward(&directory, args, sender(tx, waker.clone())).map_err(|e| e.to_string())?;
        let AcquireOutcome::Primary(guard) = result else { return Ok(None) };
        let lease = Some(Lease { directory, _guard: guard });
        Ok(Some(Self { messages: rx, waker, lease }))
    }

    /// 兼容由调用者自行管理生命周期的消息通道。
    pub(super) fn external(messages: mpsc::Receiver<SecondInstanceMessage>, waker: SharedWaker) -> Self {
        Self { messages, waker, lease: None }
    }

    /// 预占新库期间保留原库守卫及原队列。
    pub(crate) fn reserve(&self, library: &Path) -> Result<Option<Self>, String> {
        let Some(current) = &self.lease else { return Ok(None) };
        let directory = current.directory.with_file_name(library_domain(library)?);
        if directory == current.directory { return Ok(None); }
        let (tx, rx) = mpsc::channel();
        let waker = self.waker.clone();
        let guard = reserve_instance(&directory, sender(tx, waker.clone())).map_err(|e| e.to_string())?;
        let lease = Some(Lease { directory, _guard: guard });
        Ok(Some(Self { messages: rx, waker, lease }))
    }
}

/// 统一启动、搬移和 Windows 路径别名。
fn library_domain(library: &Path) -> Result<String, String> {
    litboard_db::validate_research_directory(library).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(library).map_err(|e| e.to_string())?;
    let canonical = library.canonicalize().map_err(|e| e.to_string())?;
    let key = canonical.to_string_lossy();
    let key = if cfg!(windows) { key.to_lowercase() } else { key.into_owned() };
    Ok(hex::encode(Sha256::digest(key.as_bytes())))
}

/// 仅唤醒仍持有对应库消息队列的窗口。
fn sender(tx: mpsc::Sender<SecondInstanceMessage>, waker: SharedWaker) -> impl Fn(SecondInstanceMessage) {
    move |msg| {
        if tx.send(msg).is_ok() && let Ok(slot) = waker.lock() && let Some(waker) = slot.as_ref() {
            waker.wake();
        }
    }
}
