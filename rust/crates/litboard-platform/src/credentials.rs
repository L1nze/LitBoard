//! 凭据存储抽象与安全隔离实现（阶段 5 接入 Windows 凭据管理器 / DPAPI）。

use crate::services::PlatformError;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// 凭据存储接口（WebDAV 密码、AI API Key 等敏感信息）。
pub trait CredentialStore: Send + Sync {
    /// 返回当前凭据后端名称。
    fn backend_name(&self) -> &'static str;
    /// 读取指定键的凭据值。
    fn get(&self, key: &str) -> Result<Option<String>, PlatformError>;
    /// 写入指定键的凭据值。
    fn set(&self, key: &str, secret: &str) -> Result<(), PlatformError>;
    /// 删除指定键的凭据。
    fn delete(&self, key: &str) -> Result<(), PlatformError>;
}

/// 内存隔离凭据存储（用于测试、无头烟测与阶段 1 原型）。
#[derive(Debug, Default)]
pub struct MemoryCredentialStore {
    entries: Mutex<BTreeMap<String, String>>,
}

impl MemoryCredentialStore {
    /// 创建空内存凭据库。
    pub fn new() -> Self {
        Self::default()
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn backend_name(&self) -> &'static str {
        "memory-ephemeral"
    }

    fn get(&self, key: &str) -> Result<Option<String>, PlatformError> {
        let guard = self.entries.lock().map_err(|_| PlatformError::Credential("lock poisoned".into()))?;
        Ok(guard.get(key).cloned())
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), PlatformError> {
        if key.trim().is_empty() {
            return Err(PlatformError::Credential("credential key must not be empty".into()));
        }
        let mut guard = self.entries.lock().map_err(|_| PlatformError::Credential("lock poisoned".into()))?;
        guard.insert(key.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), PlatformError> {
        let mut guard = self.entries.lock().map_err(|_| PlatformError::Credential("lock poisoned".into()))?;
        guard.remove(key);
        Ok(())
    }
}
