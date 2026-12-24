//! 将调研产物限定在本会话已登记且仍存在的附件内。

use crate::{AgentError, SessionStore};
use crate::file_tools::session_links::RegisteredOutput;

pub(super) struct Artifacts<'a> {
    pub store: &'a SessionStore,
    pub session: &'a str,
}

impl Artifacts<'_> {
    /// 固定附件归属、登记号和相对路径。
    pub fn resolve(&self, key: &str) -> Result<String, AgentError> {
        if let Some(output) = key.strip_prefix("litboard://open/output/") {
            return self.resolve_output(output).map(|()| key.to_owned());
        }
        let (lookup, expected) = self.lookup(key)?;
        let (record, path) = self.store.registered_attachment(self.session, lookup)?;
        crate::file_tools::session_links::checked_link_file(&path)?;
        let rel = record.rel_path.replace('\\', "/");
        if expected.is_some_and(|value| value != rel || record.id != lookup) || record.id.is_empty() {
            return Err(super::invalid("附件身份已失效"));
        }
        Ok(format!("session:{}|{}|{rel}", self.session, record.id))
    }

    /// 核验当前会话的已登记文件输出。
    fn resolve_output(&self, output: &str) -> Result<(), AgentError> {
        let (session, id) = output.split_once('/').filter(|(sid, _)| *sid == self.session)
            .ok_or_else(|| super::invalid("输出未在当前会话登记"))?;
        if !matches!(self.store.registered_output(session, id)?, RegisteredOutput::File(_)) {
            return Err(super::invalid("请用主库附件写入回执作为工具证据"));
        }
        Ok(())
    }

    /// 拒绝跨会话与不完整的产物身份。
    fn lookup<'a>(&self, key: &'a str) -> Result<(&'a str, Option<&'a str>), AgentError> {
        let Some(bound) = key.strip_prefix("session:") else { return Ok((key, None)) };
        let (session, rest) = bound.split_once('|').ok_or_else(|| super::invalid("附件身份无效"))?;
        let (id, path) = rest.split_once('|').ok_or_else(|| super::invalid("附件身份无效"))?;
        if session != self.session || id.is_empty() || !path.starts_with("附件/") {
            return Err(super::invalid("附件未在当前会话登记"));
        }
        Ok((id, Some(path)))
    }
}

/// 从稳定身份取出展示路径。
pub fn artifact_label(key: &str) -> &str {
    key.strip_prefix("litboard://open/output/").and_then(|v| v.split_once('/')).map(|(_, id)| id)
        .unwrap_or_else(|| key.splitn(3, '|').nth(2).unwrap_or(key))
}
