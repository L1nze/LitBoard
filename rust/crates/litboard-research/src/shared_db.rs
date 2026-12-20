//! 线程安全的调研双库共享句柄（`research.db` + `vec.db`），供主界面与后台 Agent 线程安全访问。

use crate::db::ResearchDb;
use crate::error::ResearchError;
use std::path::Path;
use std::sync::Mutex;

/// 使用互斥锁保护的 `ResearchDb` 共享包装器。
pub struct SharedResearchDb {
    inner: Mutex<ResearchDb>,
}

impl SharedResearchDb {
    /// 打开指定目录下的磁盘双库并包装为线程安全句柄。
    pub fn open(dir: &Path) -> Result<Self, ResearchError> {
        Ok(Self { inner: Mutex::new(ResearchDb::open(dir)?) })
    }

    /// 打开内存隔离双库并包装为线程安全句柄（测试或临时合成库使用）。
    pub fn open_in_memory() -> Result<Self, ResearchError> {
        Ok(Self { inner: Mutex::new(ResearchDb::open_in_memory()?) })
    }

    /// 以只读引用访问内部 `ResearchDb`。
    pub fn with_db<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&ResearchDb) -> R,
    {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    /// 以可变引用访问内部 `ResearchDb`。
    pub fn with_db_mut<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&mut ResearchDb) -> R,
    {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }
}
