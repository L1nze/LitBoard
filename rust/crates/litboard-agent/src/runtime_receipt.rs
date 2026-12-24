//! 宿主领域命令的一次性执行回执。
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// 只允许宿主完成一次实际提交结果，模型无法填充。
#[derive(Clone, Default)]
pub struct DomainReceipt(Arc<Mutex<Option<Result<Value, String>>>>);

impl std::fmt::Debug for DomainReceipt {
    /// 格式化宿主回执的调试信息并隐藏实际结果。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DomainReceipt").finish_non_exhaustive()
    }
}

impl PartialEq for DomainReceipt {
    /// 按共享回执的指针身份判断相等。
    fn eq(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
}

impl DomainReceipt {
    /// 记录宿主已经执行的真实结果，防止重复回执覆盖。
    pub fn complete(&self, result: Result<Value, String>) {
        let mut slot = self.0.lock().unwrap_or_else(|err| err.into_inner());
        if slot.is_none() { *slot = Some(result); }
    }

    /// 消费一次已完成回执，缺失回执必须当作失败。
    pub(super) fn take(&self) -> Result<Value, String> {
        self.0.lock().unwrap_or_else(|err| err.into_inner()).take()
            .unwrap_or_else(|| Err("宿主未返回实际执行回执".into()))
    }
}
