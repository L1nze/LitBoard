//! 暂存凭据修改，设置保存失败时恢复原凭据。
use litboard_platform::{CredentialStore, PlatformError};
use std::collections::BTreeMap;
use std::sync::Mutex;

type Entries = BTreeMap<String, Option<String>>;
pub(crate) struct CredentialChanges<'a> {
    store: &'a dyn CredentialStore,
    pending: Mutex<Entries>,
}

impl<'a> CredentialChanges<'a> {
    /// 建立隔离的凭据修改草稿。
    pub(crate) fn new(store: &'a dyn CredentialStore) -> Self {
        Self { store, pending: Mutex::new(BTreeMap::new()) }
    }

    /// 按差异提交凭据并执行设置写入。
    pub(crate) fn commit(self, save: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let pending = self.pending.into_inner().map_err(|_| "凭据草稿不可用")?;
        let mut changes = Vec::new();
        for (key, value) in pending {
            let before = self.store.get(&key).map_err(|_| format!("读取凭据失败：{key}"))?;
            if before != value { changes.push((key, before, value)); }
        }
        for (index, (key, _, value)) in changes.iter().enumerate() {
            if write(self.store, key, value.as_deref()).is_err() {
                return Err(rollback(self.store, &changes[..=index], format!("保存凭据失败：{key}")));
            }
        }
        save().map_err(|err| rollback(self.store, &changes, err))
    }
}

impl CredentialStore for CredentialChanges<'_> {
    /// 继承底层凭据后端名称。
    fn backend_name(&self) -> &'static str { self.store.backend_name() }

    /// 优先读取暂存值，再读取已保存值。
    fn get(&self, key: &str) -> Result<Option<String>, PlatformError> {
        match self.pending.lock().map_err(|_| unavailable())?.get(key) {
            Some(value) => Ok(value.clone()),
            None => self.store.get(key),
        }
    }

    /// 暂存新凭据。
    fn set(&self, key: &str, secret: &str) -> Result<(), PlatformError> {
        self.pending.lock().map_err(|_| unavailable())?.insert(key.to_owned(), Some(secret.to_owned()));
        Ok(())
    }

    /// 暂存删除旧凭据。
    fn delete(&self, key: &str) -> Result<(), PlatformError> {
        self.pending.lock().map_err(|_| unavailable())?.insert(key.to_owned(), None);
        Ok(())
    }
}

/// 返回凭据草稿错误。
fn unavailable() -> PlatformError { PlatformError::Credential("凭据草稿不可用".into()) }

/// 提交单个凭据槽修改。
fn write(store: &dyn CredentialStore, key: &str, value: Option<&str>) -> Result<(), PlatformError> {
    match value { Some(secret) => store.set(key, secret), None => store.delete(key) }
}

/// 恢复已经写入的凭据并报告恢复失败。
fn rollback(store: &dyn CredentialStore, changes: &[(String, Option<String>, Option<String>)], error: String) -> String {
    let failed = changes.iter().rev().filter(|(key, before, _)| {
        if store.get(key).is_ok_and(|current| current == *before) { return false; }
        write(store, key, before.as_deref()).is_err()
    }).count();
    if failed == 0 { error } else { format!("{error}，另有 {failed} 项凭据未能恢复，请核对设置") }
}
