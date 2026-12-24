//! 给每个并行阅读回归独占创建临时库，避免同一时刻争用数据库。

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) struct Temp(pub(super) PathBuf);

impl Temp {
    /// 仅接受本次成功创建的新目录。
    pub(super) fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("lb-read-history-{}-{serial}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("创建隔离库失败：{error}"),
            }
        }
    }
}

impl Drop for Temp {
    /// 清理本次测试独占的临时库。
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}
